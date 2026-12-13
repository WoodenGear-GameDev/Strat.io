//! Фаза 5 тика: разрушения, руины, BFS-каскад, награды (`35%/60%`, `1.2x` в Кольце 3),
//! авто-перевод фокуса к Ядру, смерть Ядра (`GameOver`) и пятна красного тумана.
//! Опирается на docs/architecture.md §6–§8.

use std::collections::HashMap;

use crate::building::{self, BuildingKind, SlotId};
use crate::config::BalanceConfig;
use crate::drone::{self, Drone, SquadTarget};
use crate::pve;
use crate::world::PlayerBase;

use super::hitscan::HitAttribution;
use super::targeting;

/// Событие гибели Ядра игрока для немедленной отправки `ServerMsg::GameOver`.
#[derive(Clone)]
pub struct GameOverEvent {
    pub player_id: u32,
    pub score: u32,
    pub survival_sec: u32,
    pub kills: u32,
    pub buildings_destroyed: u32,
    pub reason: String,
}

/// Пятно «красного тумана» (зона активного боя, передаётся поверх тумана войны на миникарту).
#[derive(Clone, Copy)]
pub struct RedFogSpot {
    pub x: f32,
    pub y: f32,
    pub ttl_sec: f32,
}

/// Обрабатывает все смертельные попадания тика, удаляет мёртвых дронов, рушит модули,
/// начисляет награды, обновляет красный туман и возвращает список погибших игроков (`GameOverEvent`).
pub fn resolve_destructions(
    bases: &mut HashMap<u32, PlayerBase>,
    drones: &mut Vec<Drone>,
    hits: &[HitAttribution],
    red_fog: &mut Vec<RedFogSpot>,
    dt_sec: f32,
    balance: &BalanceConfig,
) -> Vec<GameOverEvent> {
    // 1. Обновляем таймеры пятен красного тумана и добавляем новые очаги боя.
    red_fog.retain_mut(|spot| {
        spot.ttl_sec -= dt_sec;
        spot.ttl_sec > 0.0
    });
    for hit in hits {
        record_red_fog(red_fog, hit.x, hit.y, balance);
    }

    // 2. Начисляем награды за убитых дронов и удаляем всех дронов с `hp <= 0`.
    let mut drone_killers: HashMap<usize, u32> = HashMap::new();
    for hit in hits {
        if let Some(idx) = hit.killed_drone_idx {
            drone_killers.entry(idx).or_insert(hit.attacker_id);
        }
    }
    for (idx, killer_id) in drone_killers {
        if let Some(d) = drones.get(idx) {
            let spec = balance.drones.spec(d.kind);
            let ring_mult = ring_bonus_mult(d.x, d.y, balance);
            if let Some(killer) = bases.get_mut(&killer_id) {
                let energy_back = spec.cost * balance.combat.unit_kill_energy_refund_ratio;
                killer.economy.add_energy(energy_back, &killer.grid, balance);
                let essence_gain = spec.cost * balance.combat.drone_kill_score_mult * ring_mult;
                killer.economy.essence += essence_gain;
                killer.score += (spec.cost * 0.5 * ring_mult).round();
            }
        }
    }
    drones.retain(|d| d.hp > 0.0);

    // 3. Собираем последнего атакующего для каждого повреждённого здания
    //    и копим вклад урона по Ядру Улья (для дележа награды `75% / 25%`).
    let mut building_killers: HashMap<(u32, SlotId), u32> = HashMap::new();
    for hit in hits {
        if let Some((owner_id, slot)) = hit.damaged_building {
            building_killers.insert((owner_id, slot), hit.attacker_id);
            if hit.damage > 0.0
                && let Some(victim) = bases.get_mut(&owner_id)
                && victim.is_hive()
                && victim
                    .grid
                    .buildings()
                    .get(&slot)
                    .is_some_and(|b| b.kind == BuildingKind::Hq)
            {
                *victim
                    .hq_damage_by_player
                    .entry(hit.attacker_id)
                    .or_insert(0.0) += hit.damage;
            }
        }
    }

    // 4. Находим все здания с `hp <= 0` и обрабатываем разрушения (включая смерть Ядра).
    let mut dead_hq_players: Vec<(u32, Option<u32>)> = Vec::new();
    let mut destroyed_modules: Vec<(u32, SlotId, Option<u32>)> = Vec::new();

    for (&owner_id, base) in bases.iter() {
        for (&slot, b) in base.grid.buildings() {
            if b.hp <= 0.0 {
                let killer_id = building_killers.get(&(owner_id, slot)).copied();
                if b.kind == BuildingKind::Hq {
                    dead_hq_players.push((owner_id, killer_id));
                } else {
                    destroyed_modules.push((owner_id, slot, killer_id));
                }
            }
        }
    }

    // Сначала обрабатываем обычные разрушенные модули (руина + BFS-каскад + авто-фокус к Ядру).
    for (victim_id, slot, killer_id) in destroyed_modules {
        if dead_hq_players.iter().any(|(id, _)| *id == victim_id) {
            continue;
        }
        let Some(victim) = bases.get_mut(&victim_id) else {
            continue;
        };
        let Some(removed_info) = victim.grid.buildings().get(&slot).copied() else {
            continue;
        };
        let victim_is_hive = victim.is_hive();
        let (bx, by) = targeting::building_world_pos(victim, slot, balance.world.hex_size);
        let cascade_lost = building::destroy_building(&mut victim.grid, slot, balance);

        let next_focus =
            targeting::find_next_focus_toward_hq(victim, slot, balance.world.hex_size);
        let ring_mult = ring_bonus_mult(bx, by, balance);

        if let Some(kid) = killer_id
            && let Some(killer) = bases.get_mut(&kid)
        {
            if victim_is_hive {
                award_hive_module_kill(killer, removed_info.kind, balance);
                for lost in cascade_lost {
                    award_hive_module_kill(killer, lost.kind, balance);
                }
            } else {
                award_module_kill(
                    killer,
                    removed_info.kind,
                    removed_info.energy_invested,
                    removed_info.essence_invested,
                    1.0,
                    ring_mult,
                    balance,
                );
                for lost in cascade_lost {
                    award_module_kill(
                        killer,
                        lost.kind,
                        lost.energy_invested,
                        lost.essence_invested,
                        balance.combat.cascade_kill_reward_mult,
                        ring_mult,
                        balance,
                    );
                }
            }
        }

        // Авто-перевод фокуса (`find_next_focus_toward_hq`) для всех, кто бил в этот слот.
        retarget_after_module_destroyed(bases, victim_id, slot, next_focus, bx, by);
    }

    // 5. Смерть Ядра: начисляем награду, снимаем базу и дронов, формируем `GameOverEvent`.
    let mut game_overs = Vec::new();
    for (victim_id, killer_id) in dead_hq_players {
        let Some(victim) = bases.remove(&victim_id) else {
            continue;
        };
        drones.retain(|d| d.owner_id != victim_id);

        let killer_name = if victim.is_hive() {
            let hq_max_hp = balance
                .buildings
                .level(BuildingKind::Hq, victim.grid.hq_level())
                .hp;
            let cfg = &balance.pve.hive;
            let payouts = pve::split_pve_reward(
                &victim.hq_damage_by_player,
                killer_id,
                hq_max_hp,
                cfg.hq_energy_reward,
                cfg.hq_essence_reward,
                cfg.hq_score_reward,
                balance,
            );
            for payout in payouts {
                if let Some(recipient) = bases.get_mut(&payout.player_id) {
                    recipient
                        .economy
                        .add_energy(payout.energy, &recipient.grid, balance);
                    recipient.economy.essence += payout.essence;
                    recipient.score += payout.score;
                }
            }
            if let Some(kid) = killer_id
                && let Some(killer) = bases.get_mut(&kid)
            {
                killer.kills += 1;
                killer.buildings_destroyed += 1;
            }
            String::new()
        } else if let Some(kid) = killer_id
            && let Some(killer) = bases.get_mut(&kid)
        {
            let hq_idx = (victim.grid.hq_level().clamp(1, 3) - 1) as usize;
            let ring_mult = ring_bonus_mult(victim.x, victim.y, balance);
            let energy_reward = balance.combat.hq_kill_energy_min.max(
                victim.economy.energy * balance.combat.building_kill_energy_refund_ratio,
            );
            killer.economy.add_energy(energy_reward, &killer.grid, balance);
            let essence_reward = (balance.combat.hq_kill_essence_base_by_level[hq_idx]
                + victim.economy.essence * balance.combat.hq_kill_essence_vault_share)
                * ring_mult;
            killer.economy.essence += essence_reward;
            killer.score += balance.combat.hq_kill_score_by_level[hq_idx] * ring_mult;
            killer.kills += 1;
            killer.buildings_destroyed += 1;
            killer.nickname.clone()
        } else {
            "Арена".to_string()
        };

        // Деградируем `SquadTarget::Entity` всех атакующих погибшей базы в `Point(last_x, last_y)`.
        for base in bases.values_mut() {
            if base.manual_focus.is_some_and(|(id, _)| id == victim_id) {
                base.manual_focus = None;
            }
            if base.shared_breach_target.is_some_and(|(id, _)| id == victim_id) {
                base.shared_breach_target = None;
            }
            if let SquadTarget::Entity {
                target_player_id,
                last_x,
                last_y,
                ..
            } = base.squad_target
                && target_player_id == victim_id
            {
                base.squad_target = SquadTarget::Point {
                    x: last_x,
                    y: last_y,
                };
            }
        }

        if !victim.is_hive() {
            game_overs.push(GameOverEvent {
                player_id: victim_id,
                score: victim.score.round() as u32,
                survival_sec: victim.survival_sec.floor() as u32,
                kills: victim.kills,
                buildings_destroyed: victim.buildings_destroyed,
                reason: format!("Ядро уничтожено ({killer_name})"),
            });
        }
    }

    game_overs
}

/// Награда за разрушение модуля аванпоста Улья: `+5` Эссенции только за Генератор (`0` за Турели/Казармы) и `+50` очков.
fn award_hive_module_kill(killer: &mut PlayerBase, kind: BuildingKind, balance: &BalanceConfig) {
    if kind == BuildingKind::Generator {
        killer.economy.essence += balance.pve.hive.generator_essence_reward;
    }
    killer.score += balance.pve.hive.module_score_reward;
    killer.buildings_destroyed += 1;
}

#[allow(clippy::too_many_arguments)]
fn award_module_kill(
    killer: &mut PlayerBase,
    kind: BuildingKind,
    energy_invested: f32,
    essence_invested: f32,
    cascade_mult: f32,
    ring_mult: f32,
    balance: &BalanceConfig,
) {
    let c = &balance.combat;
    let energy_back = energy_invested * c.building_kill_energy_refund_ratio * cascade_mult;
    killer.economy.add_energy(energy_back, &killer.grid, balance);

    let essence_from_energy = energy_invested * c.module_kill_essence_energy_ratio;
    let essence_from_special = essence_invested * c.special_module_kill_essence_ratio;
    killer.economy.essence += (essence_from_energy + essence_from_special) * cascade_mult * ring_mult;

    let base_score = if kind == BuildingKind::Node {
        c.node_kill_score
    } else {
        energy_invested * c.module_kill_score_mult
    };
    killer.score += base_score * cascade_mult * ring_mult;
    killer.buildings_destroyed += 1;
}

fn retarget_after_module_destroyed(
    bases: &mut HashMap<u32, PlayerBase>,
    victim_id: u32,
    destroyed_slot: SlotId,
    next_slot: Option<SlotId>,
    last_x: f32,
    last_y: f32,
) {
    for base in bases.values_mut() {
        if base.manual_focus == Some((victim_id, destroyed_slot)) {
            base.manual_focus = next_slot.map(|s| (victim_id, s));
        }
        if base.shared_breach_target == Some((victim_id, destroyed_slot)) {
            base.shared_breach_target = next_slot.map(|s| (victim_id, s));
        }
        if let SquadTarget::Entity {
            target_player_id,
            slot,
            ..
        } = base.squad_target
            && target_player_id == victim_id
            && slot == destroyed_slot
        {
            base.squad_target = match next_slot {
                Some(ns) => SquadTarget::Entity {
                    target_player_id: victim_id,
                    slot: ns,
                    last_x,
                    last_y,
                },
                None => SquadTarget::Point {
                    x: last_x,
                    y: last_y,
                },
            };
        }
    }
}

fn ring_bonus_mult(x: f32, y: f32, balance: &BalanceConfig) -> f32 {
    if drone::ring_of_point(x, y, balance) == 3 {
        balance.combat.ring3_kill_bonus
    } else {
        1.0
    }
}

fn record_red_fog(spots: &mut Vec<RedFogSpot>, x: f32, y: f32, balance: &BalanceConfig) {
    let cluster_r = balance.combat.combat_heat_cluster_radius;
    let ttl = balance.combat.combat_heat_ttl_sec;
    for spot in spots.iter_mut() {
        if (spot.x - x).hypot(spot.y - y) <= cluster_r {
            spot.x = spot.x * 0.7 + x * 0.3;
            spot.y = spot.y * 0.7 + y * 0.3;
            spot.ttl_sec = ttl;
            return;
        }
    }
    if spots.len() < balance.combat.combat_heat_max_spots {
        spots.push(RedFogSpot { x, y, ttl_sec: ttl });
    }
}
