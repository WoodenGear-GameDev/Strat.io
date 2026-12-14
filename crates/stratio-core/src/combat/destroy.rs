//! Фаза 5 тика: разрушения, руины, BFS-каскад, PvP-награды, авто-перевод фокуса к Ядру,
//! смерть Ядра (`GameOver`) и пятна красного тумана (`docs/architecture.md` §6–§8).
//! Не зависит от `pve/` — факты уничтожения модулей/Ядер Улья возвращаются в `DestroyOutcome`.

use std::collections::BTreeMap;

use crate::arena;
use crate::building;
use crate::config::BalanceConfig;
use crate::drone;
use crate::targeting;
use crate::types::{BuildingKind, SlotId, TargetSlot};
use crate::world::{CoreEvent, DronesState, GameOverEvent, PlayerBase, RedFogSpot};

use super::hitscan::{HitAttribution, HitTarget};

/// Факт разрушения модуля Улья (передаётся в `pve::apply_hive_kill_rewards`).
pub(crate) struct HiveModuleKill {
    pub killer_id: u32,
    pub kind: BuildingKind,
}

/// Факт разрушения Ядра Улья (передаётся в `pve::apply_hive_kill_rewards`).
pub(crate) struct HiveHqKill {
    pub killer_id: Option<u32>,
    pub hq_level: u8,
    pub damage_by_player: BTreeMap<u32, f32>,
}

/// Итог Фазы 5: события `GameOver` и факты PvE-убийств Улья для расчёта наград в `pve/`.
pub(crate) struct DestroyOutcome {
    pub game_overs: Vec<GameOverEvent>,
    pub hive_module_kills: Vec<HiveModuleKill>,
    pub hive_hq_kills: Vec<HiveHqKill>,
}

/// Обрабатывает все смертельные попадания тика, удаляет мёртвых дронов, рушит модули,
/// начисляет PvP-награды, ретаргетит все разрушенные (вкл. каскадные!) слоты и обновляет красный туман.
pub(crate) fn resolve_destructions(
    bases: &mut BTreeMap<u32, PlayerBase>,
    drones: &mut DronesState,
    red_fog: &mut Vec<RedFogSpot>,
    hits: &[HitAttribution],
    dt_sec: f32,
    balance: &BalanceConfig,
    mut core_events: Option<&mut Vec<CoreEvent>>,
) -> DestroyOutcome {
    red_fog.retain_mut(|spot| {
        spot.ttl_sec -= dt_sec;
        spot.ttl_sec > 0.0
    });
    for hit in hits {
        record_red_fog(red_fog, hit.x, hit.y, balance);
    }

    let mut drone_killers: BTreeMap<usize, u32> = BTreeMap::new();
    let mut building_killers: BTreeMap<(u32, SlotId), u32> = BTreeMap::new();
    for hit in hits {
        match hit.target {
            HitTarget::KilledDrone(idx) => {
                drone_killers.entry(idx).or_insert(hit.attacker_id);
            }
            HitTarget::DamagedBuilding(ts) => {
                building_killers.insert((ts.owner_id, ts.slot), hit.attacker_id);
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
                    ring: arena::ring_index_at(d.x, d.y, balance),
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
            let cap = building::effective_energy_cap(&killer.grid, killer.is_hive(), balance);
            let energy_back = spec.cost * balance.combat.unit_kill_energy_refund_ratio;
            killer.economy.add_energy(energy_back, cap);
            killer
                .economy
                .add_essence(spec.cost * balance.combat.drone_kill_essence_ratio * ring_mult);
            killer.score += (spec.hp * balance.combat.drone_kill_score_mult * ring_mult).round();
        }
    }
    drones.items.retain(|d| d.hp > 0.0);

    let mut dead_hq_players: Vec<(u32, Option<u32>)> = Vec::new();
    let mut destroyed_modules: Vec<(TargetSlot, Option<u32>)> = Vec::new();
    for (&owner_id, base) in bases.iter() {
        for (&slot, b) in base.grid.buildings() {
            if b.hp <= 0.0 {
                let killer_id = building_killers.get(&(owner_id, slot)).copied();
                if b.kind == BuildingKind::Hq {
                    dead_hq_players.push((owner_id, killer_id));
                } else {
                    destroyed_modules.push((TargetSlot { owner_id, slot }, killer_id));
                }
            }
        }
    }

    let mut hive_module_kills = Vec::new();
    let mut hive_hq_kills = Vec::new();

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
        let (victim_x, victim_y) = (victim.x, victim.y);
        let (bx, by) = arena::slot_world_pos(victim_x, victim_y, ts.slot, balance.world.hex_size);
        let cascade_lost = building::destroy_building(&mut victim.grid, ts.slot, balance);

        if let Some(ev) = core_events.as_deref_mut() {
            ev.push(CoreEvent::ModuleDestroyed {
                owner_id: ts.owner_id,
                kind: removed_info.kind,
                via_cascade: false,
            });
            for &(_, lost) in &cascade_lost {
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

        if let Some(kid) = killer_id {
            if victim_is_hive {
                hive_module_kills.push(HiveModuleKill {
                    killer_id: kid,
                    kind: removed_info.kind,
                });
                for &(_, lost) in &cascade_lost {
                    hive_module_kills.push(HiveModuleKill {
                        killer_id: kid,
                        kind: lost.kind,
                    });
                }
            } else if let Some(killer) = bases.get_mut(&kid) {
                award_module_kill(
                    killer,
                    removed_info.kind,
                    removed_info.energy_invested,
                    removed_info.essence_invested,
                    1.0,
                    ring_mult,
                    balance,
                );
                for &(_, lost) in &cascade_lost {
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
        for (lost_slot, _) in cascade_lost {
            let lost_pos =
                arena::slot_world_pos(victim_x, victim_y, lost_slot, balance.world.hex_size);
            retarget_attackers(
                bases,
                ts.owner_id,
                Some(lost_slot),
                next_focus,
                Some(lost_pos),
            );
        }
    }

    let mut game_overs = Vec::new();
    for (victim_id, killer_id) in dead_hq_players {
        let Some(victim) = bases.remove(&victim_id) else {
            continue;
        };
        if let Some(ev) = core_events.as_deref_mut() {
            let killer_ring = killer_id
                .and_then(|kid| bases.get(&kid))
                .map(|kb| arena::ring_index_at(kb.x, kb.y, balance));
            ev.push(CoreEvent::HqDestroyed {
                victim_id,
                killer_id,
                victim_ring: arena::ring_index_at(victim.x, victim.y, balance),
                killer_ring,
                victim_hq_level: victim.grid.hq_level(),
                victim_is_hive: victim.is_hive(),
            });
        }
        drones.remove_player_drones(victim_id);

        let victim_is_hive = victim.is_hive();
        let killer_name = if victim_is_hive {
            hive_hq_kills.push(HiveHqKill {
                killer_id,
                hq_level: victim.grid.hq_level(),
                damage_by_player: victim.combat.hq_damage_by_player,
            });
            String::new()
        } else if let Some(kid) = killer_id
            && let Some(killer) = bases.get_mut(&kid)
        {
            let hq_idx = (victim.grid.hq_level().clamp(1, 3) - 1) as usize;
            let ring_mult = ring_bonus_mult(victim.x, victim.y, balance);
            let cap = building::effective_energy_cap(&killer.grid, killer.is_hive(), balance);
            let energy_reward = balance.combat.hq_kill_energy_min.max(
                victim.economy.energy() * balance.combat.building_kill_energy_refund_ratio,
            );
            killer.economy.add_energy(energy_reward, cap);
            let essence_reward = (balance.combat.hq_kill_essence_base_by_level[hq_idx]
                + victim.economy.essence() * balance.combat.hq_kill_essence_vault_share)
                * ring_mult;
            killer.economy.add_essence(essence_reward);
            killer.score += balance.combat.hq_kill_score_by_level[hq_idx] * ring_mult;
            killer.kills += 1;
            killer.buildings_destroyed += 1;
            killer.nickname.clone()
        } else {
            "Арена".to_string()
        };

        retarget_attackers(bases, victim_id, None, None, None);

        if !victim_is_hive {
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

    DestroyOutcome {
        game_overs,
        hive_module_kills,
        hive_hq_kills,
    }
}

/// Переводит `manual_focus` (в `combat`) и `SquadTarget::Entity` (через `drone::retarget_squads`)
/// всех атакующих после исчезновения слота (`Some(slot)`) или всей базы (`None`).
pub(crate) fn retarget_attackers(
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
    }

    drone::retarget_squads(bases, victim_id, slot_filter, next_slot, fallback_xy);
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
    let cap = building::effective_energy_cap(&killer.grid, killer.is_hive(), balance);
    let energy_back = energy_invested * c.building_kill_energy_refund_ratio * cascade_mult;
    killer.economy.add_energy(energy_back, cap);

    let essence_from_energy = energy_invested * c.module_kill_essence_energy_ratio;
    let essence_from_special = essence_invested * c.special_module_kill_essence_ratio;
    killer
        .economy
        .add_essence((essence_from_energy + essence_from_special) * cascade_mult * ring_mult);

    let base_score = if kind == BuildingKind::Node {
        c.node_kill_score
    } else {
        energy_invested * c.module_kill_score_mult
    };
    killer.score += base_score * cascade_mult * ring_mult;
    killer.buildings_destroyed += 1;
}

fn ring_bonus_mult(x: f32, y: f32, balance: &BalanceConfig) -> f32 {
    if arena::ring_of_point(x, y, balance) == 3 {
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
