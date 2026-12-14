//! Фаза 5 тика: разрушения, руины, BFS-каскад, награды (`35%/60%`, `1.2x` в Кольце 3),
//! авто-перевод фокуса к Ядру, смерть Ядра (`GameOver`) и пятна красного тумана.
//! Опирается на docs/architecture.md §6–§8.

use std::collections::{BTreeMap, HashMap};

use crate::building::{self, BuildingKind, SlotId};
use crate::config::BalanceConfig;
use crate::drone::{self, DronesState, SquadOrder, SquadTarget};
use crate::pve;
use crate::world::PlayerBase;

use super::hitscan::{HitAttribution, HitTarget};
use super::state::CoreEvent;
use super::targeting::{self, TargetSlot};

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
    bases: &mut BTreeMap<u32, PlayerBase>,
    drones: &mut DronesState,
    red_fog: &mut Vec<RedFogSpot>,
    hits: &[HitAttribution],
    dt_sec: f32,
    balance: &BalanceConfig,
    mut core_events: Option<&mut Vec<CoreEvent>>,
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
    let mut drone_killers: BTreeMap<usize, u32> = BTreeMap::new();
    let mut building_killers: HashMap<TargetSlot, u32> = HashMap::new();
    for hit in hits {
        match hit.target {
            HitTarget::KilledDrone(idx) => {
                drone_killers.entry(idx).or_insert(hit.attacker_id);
            }
            HitTarget::DamagedBuilding(ts) => {
                building_killers.insert(ts, hit.attacker_id);
                if hit.damage > 0.0
                    && let Some(victim) = bases.get_mut(&ts.owner_id)
                    && victim.is_hive()
                    && victim
                        .grid
                        .buildings()
                        .get(&ts.slot)
                        .is_some_and(|b| b.kind == BuildingKind::Hq)
                {
                    *victim
                        .combat
                        .hq_damage_by_player
                        .entry(hit.attacker_id)
                        .or_insert(0.0) += hit.damage;
                }
            }
            HitTarget::DamagedDrone => {}
        }
    }

    if let Some(ev) = core_events.as_deref_mut() {
        for (idx, d) in drones.items.iter().enumerate() {
            if d.hp <= 0.0 {
                ev.push(CoreEvent::DroneKilled {
                    victim_owner_id: d.owner_id,
                    killer_id: drone_killers.get(&idx).copied(),
                    ring: ring_index_at(d.x, d.y, balance),
                    is_garrison: !d.state.is_squad(),
                });
            }
        }
    }
    for (idx, killer_id) in drone_killers {
        if let Some(d) = drones.items.get(idx)
            && let Some(killer) = bases.get_mut(&killer_id)
        {
            let spec = balance.drones.spec(d.kind);
            let ring_mult = ring_bonus_mult(d.x, d.y, balance);
            let energy_back = spec.cost * balance.combat.unit_kill_energy_refund_ratio;
            killer.economy.add_energy(energy_back, &killer.grid, balance);
            killer.economy.essence +=
                spec.cost * balance.combat.drone_kill_essence_ratio * ring_mult;
            killer.score += (spec.hp * balance.combat.drone_kill_score_mult * ring_mult).round();
        }
    }
    drones.items.retain(|d| d.hp > 0.0);

    // 3. Находим все здания с `hp <= 0` и разделяем на обычные модули и гибель Ядра.
    let mut dead_hq_players: Vec<(u32, Option<u32>)> = Vec::new();
    let mut destroyed_modules: Vec<(TargetSlot, Option<u32>)> = Vec::new();

    for (&owner_id, base) in bases.iter() {
        for (&slot, b) in base.grid.buildings() {
            if b.hp <= 0.0 {
                let ts = TargetSlot { owner_id, slot };
                let killer_id = building_killers.get(&ts).copied();
                if b.kind == BuildingKind::Hq {
                    dead_hq_players.push((owner_id, killer_id));
                } else {
                    destroyed_modules.push((ts, killer_id));
                }
            }
        }
    }

    // 4. Обычные разрушенные модули (руина + BFS-каскад + награды + авто-фокус к Ядру).
    for (ts, killer_id) in destroyed_modules {
        if dead_hq_players.iter().any(|(id, _)| *id == ts.owner_id) {
            continue;
        }
        let Some(victim) = bases.get_mut(&ts.owner_id) else {
            continue;
        };
        let Some(removed_info) = victim.grid.buildings().get(&ts.slot).copied() else {
            continue;
        };
        let victim_is_hive = victim.is_hive();
        let (bx, by) = targeting::building_world_pos(victim, ts.slot, balance.world.hex_size);
        let cascade_lost = building::destroy_building(&mut victim.grid, ts.slot, balance);
        if let Some(ev) = core_events.as_deref_mut() {
            ev.push(CoreEvent::ModuleDestroyed {
                owner_id: ts.owner_id,
                kind: removed_info.kind,
                via_cascade: false,
            });
            for lost in &cascade_lost {
                ev.push(CoreEvent::ModuleDestroyed {
                    owner_id: ts.owner_id,
                    kind: lost.kind,
                    via_cascade: true,
                });
            }
        }
        let next_focus =
            targeting::find_next_focus_toward_hq(victim, ts.slot, balance.world.hex_size);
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

        retarget_attackers(bases, ts.owner_id, Some(ts.slot), next_focus, Some((bx, by)));
    }

    // 5. Смерть Ядра: начисляем награду, снимаем базу и дронов, очищаем чужой фокус/приказы.
    let mut game_overs = Vec::new();
    for (victim_id, killer_id) in dead_hq_players {
        let Some(victim) = bases.remove(&victim_id) else {
            continue;
        };
        if let Some(ev) = core_events.as_deref_mut() {
            let killer_ring = killer_id
                .and_then(|kid| bases.get(&kid))
                .map(|kb| ring_index_at(kb.x, kb.y, balance));
            ev.push(CoreEvent::HqDestroyed {
                victim_id,
                killer_id,
                victim_ring: ring_index_at(victim.x, victim.y, balance),
                killer_ring,
                victim_hq_level: victim.grid.hq_level(),
                victim_is_hive: victim.is_hive(),
            });
        }
        drones.remove_player_drones(victim_id);

        let killer_name = if victim.is_hive() {
            let hq_max_hp = balance
                .buildings
                .level(BuildingKind::Hq, victim.grid.hq_level())
                .hp;
            let cfg = &balance.pve.hive;
            let payouts = pve::split_pve_reward(
                &victim.combat.hq_damage_by_player,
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

        retarget_attackers(bases, victim_id, None, None, None);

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

/// Переводит `manual_focus` и `SquadTarget::Entity` всех атакующих после исчезновения
/// конкретного модуля (`slot_filter = Some(slot)`) или всей базы (`slot_filter = None`).
pub fn retarget_attackers(
    bases: &mut BTreeMap<u32, PlayerBase>,
    victim_id: u32,
    slot_filter: Option<SlotId>,
    next_slot: Option<SlotId>,
    fallback_xy: Option<(f32, f32)>,
) {
    let matches_slot = |slot: SlotId| slot_filter.is_none_or(|target| target == slot);

    for base in bases.values_mut() {
        if let Some(focus) = base.combat.manual_focus
            && focus.owner_id == victim_id
            && matches_slot(focus.slot)
        {
            base.combat.manual_focus = next_slot.map(|slot| TargetSlot {
                owner_id: victim_id,
                slot,
            });
        }

        if let SquadOrder::Active {
            target:
                SquadTarget::Entity {
                    target_player_id,
                    slot,
                    last_x,
                    last_y,
                },
            had_drones,
        } = base.squad.order
            && target_player_id == victim_id
            && matches_slot(slot)
        {
            let (fx, fy) = fallback_xy.unwrap_or((last_x, last_y));
            let new_target = match next_slot {
                Some(ns) => SquadTarget::Entity {
                    target_player_id: victim_id,
                    slot: ns,
                    last_x: fx,
                    last_y: fy,
                },
                None => SquadTarget::Point { x: fx, y: fy },
            };
            base.squad.order = SquadOrder::Active {
                target: new_target,
                had_drones,
            };
        }
    }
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
    killer.economy.essence +=
        (essence_from_energy + essence_from_special) * cascade_mult * ring_mult;

    let base_score = if kind == BuildingKind::Node {
        c.node_kill_score
    } else {
        energy_invested * c.module_kill_score_mult
    };
    killer.score += base_score * cascade_mult * ring_mult;
    killer.buildings_destroyed += 1;
}

fn ring_index_at(x: f32, y: f32, balance: &BalanceConfig) -> u8 {
    let r = x.hypot(y);
    if r <= balance.world.ring1_radius {
        0
    } else if r <= balance.world.ring2_radius {
        1
    } else {
        2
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
