//! Фаза 5 тика: разрушения, руины, BFS-каскад, PvP-награды, авто-перевод фокуса к Ядру,
//! смерть Ядра (`GameOver`) и пятна красного тумана (`docs/architecture.md` §6–§8).

use std::collections::BTreeMap;

use crate::arena;
use crate::building;
use crate::config::BalanceConfig;
use crate::drone;
use crate::targeting;
use crate::types::{BuildingKind, SlotId, TargetSlot};
use crate::world::{
    CoreEvent, DronesState, GameOverEvent, PlayerBase, RedFogSpot, RewardBurstEvent,
};

use super::hitscan::{HitAttribution, HitTarget};

/// Обрабатывает все смертельные попадания тика, удаляет мёртвых дронов, рушит модули,
/// начисляет PvP-награды, ретаргетит все разрушенные (вкл. каскадные!) слоты и обновляет красный туман.
#[allow(clippy::too_many_arguments)]
pub(crate) fn resolve_destructions(
    bases: &mut BTreeMap<u32, PlayerBase>,
    drones: &mut DronesState,
    red_fog: &mut Vec<RedFogSpot>,
    bursts: &mut Vec<RewardBurstEvent>,
    hits: &[HitAttribution],
    dt_sec: f32,
    balance: &BalanceConfig,
    mut core_events: Option<&mut Vec<CoreEvent>>,
) -> Vec<GameOverEvent> {
    red_fog.retain_mut(|spot| {
        spot.ttl_sec -= dt_sec;
        spot.ttl_sec > 0.0
    });
    for hit in hits {
        record_red_fog(red_fog, hit.x, hit.y, balance);
    }

    let (drone_killers, building_killers) = collect_hit_killers(hits);
    resolve_dead_drones(
        bases,
        drones,
        &drone_killers,
        bursts,
        balance,
        core_events.as_deref_mut(),
    );

    let (dead_hq_players, destroyed_modules) = collect_dead_buildings(bases, &building_killers);
    resolve_destroyed_modules(
        bases,
        &destroyed_modules,
        &dead_hq_players,
        bursts,
        balance,
        core_events.as_deref_mut(),
    );
    resolve_dead_hqs(
        bases,
        drones,
        &dead_hq_players,
        bursts,
        balance,
        core_events.as_deref_mut(),
    )
}

fn collect_hit_killers(
    hits: &[HitAttribution],
) -> (BTreeMap<usize, u32>, BTreeMap<(u32, SlotId), u32>) {
    let mut drone_killers = BTreeMap::new();
    let mut building_killers = BTreeMap::new();
    for hit in hits {
        match hit.target {
            HitTarget::KilledDrone(idx) => {
                drone_killers.entry(idx).or_insert(hit.attacker_id);
            }
            HitTarget::DamagedBuilding(ts) => {
                building_killers.insert((ts.owner_id, ts.slot), hit.attacker_id);
            }
            HitTarget::DamagedDrone => {}
        }
    }
    (drone_killers, building_killers)
}

fn resolve_dead_drones(
    bases: &mut BTreeMap<u32, PlayerBase>,
    drones: &mut DronesState,
    drone_killers: &BTreeMap<usize, u32>,
    bursts: &mut Vec<RewardBurstEvent>,
    balance: &BalanceConfig,
    mut core_events: Option<&mut Vec<CoreEvent>>,
) {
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
    for (&idx, &killer_id) in drone_killers {
        let (Some(d), Some(killer)) = (drones.items.get(idx), bases.get_mut(&killer_id)) else {
            continue;
        };
        let spec = balance.drones.spec(d.kind);
        let ring_mult = ring_bonus_mult(d.x, d.y, balance);
        killer.grant_reward(
            d.x,
            d.y,
            spec.cost * balance.combat.unit_kill_energy_refund_ratio,
            spec.cost * balance.combat.drone_kill_essence_ratio * ring_mult,
            (spec.hp * balance.combat.drone_kill_score_mult * ring_mult).round(),
            bursts,
        );
    }
    drones.items.retain(|d| d.hp > 0.0);
}

fn collect_dead_buildings(
    bases: &BTreeMap<u32, PlayerBase>,
    building_killers: &BTreeMap<(u32, SlotId), u32>,
) -> (Vec<(u32, Option<u32>)>, Vec<(TargetSlot, Option<u32>)>) {
    let mut dead_hq_players = Vec::new();
    let mut destroyed_modules = Vec::new();
    for (&owner_id, base) in bases {
        for (&slot, b) in base.grid.buildings() {
            if b.hp > 0.0 {
                continue;
            }
            let killer_id = building_killers.get(&(owner_id, slot)).copied();
            if b.kind == BuildingKind::Hq {
                dead_hq_players.push((owner_id, killer_id));
            } else {
                destroyed_modules.push((TargetSlot { owner_id, slot }, killer_id));
            }
        }
    }
    (dead_hq_players, destroyed_modules)
}

fn resolve_destroyed_modules(
    bases: &mut BTreeMap<u32, PlayerBase>,
    destroyed_modules: &[(TargetSlot, Option<u32>)],
    dead_hq_players: &[(u32, Option<u32>)],
    bursts: &mut Vec<RewardBurstEvent>,
    balance: &BalanceConfig,
    mut core_events: Option<&mut Vec<CoreEvent>>,
) {
    for &(ts, killer_id) in destroyed_modules {
        if dead_hq_players.iter().any(|(id, _)| *id == ts.owner_id) {
            continue;
        }
        let Some(victim) = bases.get_mut(&ts.owner_id) else {
            continue;
        };
        let Some(removed_info) = victim.grid.buildings().get(&ts.slot).copied() else {
            continue;
        };
        let (victim_x, victim_y) = (victim.x, victim.y);
        let (bx, by) = arena::slot_world_pos(victim_x, victim_y, ts.slot, balance.world.hex_size);
        let cascade_lost = building::destroy_building(&mut victim.grid, ts.slot, balance);
        let next_focus = targeting::find_next_focus_toward_hq(victim, ts.slot, balance.world.hex_size);
        let ring_mult = ring_bonus_mult(bx, by, balance);

        let all_lost: Vec<_> = std::iter::once((ts.slot, removed_info, false))
            .chain(cascade_lost.into_iter().map(|(s, b)| (s, b, true)))
            .collect();

        if let Some(ev) = core_events.as_deref_mut() {
            for &(_, info, via_cascade) in &all_lost {
                ev.push(CoreEvent::ModuleDestroyed {
                    owner_id: ts.owner_id,
                    kind: info.kind,
                    via_cascade,
                });
            }
        }

        if let Some(kid) = killer_id {
            award_lost_modules(
                bases,
                kid,
                victim_x,
                victim_y,
                &all_lost,
                ring_mult,
                bursts,
                balance,
            );
        }

        for &(lost_slot, _, _) in &all_lost {
            let lost_pos = arena::slot_world_pos(victim_x, victim_y, lost_slot, balance.world.hex_size);
            retarget_attackers(bases, ts.owner_id, Some(lost_slot), next_focus, Some(lost_pos));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn award_lost_modules(
    bases: &mut BTreeMap<u32, PlayerBase>,
    killer_id: u32,
    victim_x: f32,
    victim_y: f32,
    all_lost: &[(SlotId, crate::building::Building, bool)],
    ring_mult: f32,
    bursts: &mut Vec<RewardBurstEvent>,
    balance: &BalanceConfig,
) {
    let hex_size = balance.world.hex_size;
    let Some(killer) = bases.get_mut(&killer_id) else {
        return;
    };
    for &(slot, info, via_cascade) in all_lost {
        let (x, y) = arena::slot_world_pos(victim_x, victim_y, slot, hex_size);
        let mult = if via_cascade { balance.combat.cascade_kill_reward_mult } else { 1.0 };
        award_module_kill(
            killer,
            x,
            y,
            info.kind,
            info.energy_invested,
            info.essence_invested,
            mult,
            ring_mult,
            bursts,
            balance,
        );
    }
}

fn resolve_dead_hqs(
    bases: &mut BTreeMap<u32, PlayerBase>,
    drones: &mut DronesState,
    dead_hq_players: &[(u32, Option<u32>)],
    bursts: &mut Vec<RewardBurstEvent>,
    balance: &BalanceConfig,
    mut core_events: Option<&mut Vec<CoreEvent>>,
) -> Vec<GameOverEvent> {
    let mut game_overs = Vec::new();

    for &(victim_id, killer_id) in dead_hq_players {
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
            });
        }
        drones.remove_player_drones(victim_id);

        let killer_name = award_pvp_hq_kill(bases, &victim, killer_id, bursts, balance);

        retarget_attackers(bases, victim_id, None, None, None);

        game_overs.push(GameOverEvent {
            player_id: victim_id,
            score: victim.score.round() as u32,
            survival_sec: victim.survival_sec.floor() as u32,
            kills: victim.kills,
            buildings_destroyed: victim.buildings_destroyed,
            reason: format!("Ядро уничтожено ({killer_name})"),
        });
    }
    game_overs
}

fn award_pvp_hq_kill(
    bases: &mut BTreeMap<u32, PlayerBase>,
    victim: &PlayerBase,
    killer_id: Option<u32>,
    bursts: &mut Vec<RewardBurstEvent>,
    balance: &BalanceConfig,
) -> String {
    let Some(killer) = killer_id.and_then(|kid| bases.get_mut(&kid)) else {
        return "Арена".to_string();
    };
    let hq_idx = (victim.grid.hq_level().clamp(1, 3) - 1) as usize;
    let ring_mult = ring_bonus_mult(victim.x, victim.y, balance);
    let energy_reward = balance.combat.hq_kill_energy_min.max(
        victim.economy.energy() * balance.combat.building_kill_energy_refund_ratio,
    );
    let essence_reward = (balance.combat.hq_kill_essence_base_by_level[hq_idx]
        + victim.economy.essence() * balance.combat.hq_kill_essence_vault_share)
        * ring_mult;
    killer.grant_reward(
        victim.x,
        victim.y,
        energy_reward,
        essence_reward,
        balance.combat.hq_kill_score_by_level[hq_idx] * ring_mult,
        bursts,
    );
    killer.kills += 1;
    killer.buildings_destroyed += 1;
    killer.nickname.clone()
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
    x: f32,
    y: f32,
    kind: BuildingKind,
    energy_invested: f32,
    essence_invested: f32,
    cascade_mult: f32,
    ring_mult: f32,
    bursts: &mut Vec<RewardBurstEvent>,
    balance: &BalanceConfig,
) {
    let c = &balance.combat;
    let energy_back = energy_invested * c.building_kill_energy_refund_ratio * cascade_mult;
    let essence_from_energy = energy_invested * c.module_kill_essence_energy_ratio;
    let essence_from_special = essence_invested * c.special_module_kill_essence_ratio;
    let base_score = if kind == BuildingKind::Node {
        c.node_kill_score
    } else {
        energy_invested * c.module_kill_score_mult
    };
    killer.grant_reward(
        x,
        y,
        energy_back,
        (essence_from_energy + essence_from_special) * cascade_mult * ring_mult,
        base_score * cascade_mult * ring_mult,
        bursts,
    );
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
