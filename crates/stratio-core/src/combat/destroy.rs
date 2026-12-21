//! Фаза 5 тика: единый конвейер разрушений (дроны, модули + каскад, Ядра, Аттракторы, кристаллы),
//! награды, ретаргет приказов через `orders.rs` и `GameOverEvent` (`docs/architecture.md` §6–§9).

use std::collections::BTreeMap;

use crate::arena;
use crate::building;
use crate::config::BalanceConfig;
use crate::orders;
use crate::targeting;
use stratio_types::{BuildingKind, SlotId, StaticTargetRef, TargetSlot};
use crate::world::{
    Attractor, CoreEvent, Crystal, DronesState, GameOverEvent, PlayerBase, RewardBurstEvent,
};

use super::hitscan::{HitAttribution, HitTarget, StaticDamageHit};

/// Обрабатывает все смертельные попадания тика в строгом порядке:
/// `dead_drones -> dead_modules -> dead_hqs -> dead_attractors -> dead_crystals`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn resolve_destructions(
    bases: &mut BTreeMap<u32, PlayerBase>,
    drones: &mut DronesState,
    attractors: &mut Vec<Attractor>,
    crystals: &mut Vec<Crystal>,
    bursts: &mut Vec<RewardBurstEvent>,
    hits: &[HitAttribution],
    static_hits: &[StaticDamageHit],
    balance: &BalanceConfig,
    mut core_events: Option<&mut Vec<CoreEvent>>,
) -> Vec<GameOverEvent> {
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
    let game_overs = resolve_dead_hqs(
        bases,
        drones,
        &dead_hq_players,
        bursts,
        balance,
        core_events,
    );

    let (attractor_killers, crystal_killers) = collect_pve_killers(static_hits);
    resolve_destroyed_attractors(bases, bursts, attractors, &attractor_killers, balance);
    resolve_destroyed_crystals(bases, bursts, crystals, &crystal_killers, balance);

    game_overs
}

fn collect_pve_killers(
    static_hits: &[StaticDamageHit],
) -> (BTreeMap<u32, u32>, BTreeMap<u32, u32>) {
    let mut attractor_killers = BTreeMap::new();
    let mut crystal_killers = BTreeMap::new();
    for hit in static_hits {
        if hit.damage <= 0.0 {
            continue;
        }
        match hit.target {
            StaticTargetRef::Attractor(id) => {
                attractor_killers.insert(id, hit.attacker_id);
            }
            StaticTargetRef::Crystal(id) => {
                crystal_killers.insert(id, hit.attacker_id);
            }
            StaticTargetRef::Building(_) => {}
        }
    }
    (attractor_killers, crystal_killers)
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
    core_events: Option<&mut Vec<CoreEvent>>,
) {
    if let Some(ev) = core_events {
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
            0.0,
            (spec.hp * balance.combat.drone_kill_score_mult * ring_mult).round(),
            bursts,
        );
    }
    drones.items.retain(|d| d.hp > 0.0);
}

type DeadBuildings = (Vec<(u32, Option<u32>)>, Vec<(TargetSlot, Option<u32>)>);

fn collect_dead_buildings(
    bases: &BTreeMap<u32, PlayerBase>,
    building_killers: &BTreeMap<(u32, SlotId), u32>,
) -> DeadBuildings {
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
            orders::retarget_building_attackers(
                bases,
                ts.owner_id,
                Some(lost_slot),
                next_focus,
                Some(lost_pos),
            );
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

        orders::retarget_building_attackers(bases, victim_id, None, None, None);

        game_overs.push(GameOverEvent {
            player_id: victim_id,
            score: victim.score.round() as u32,
            survival_sec: victim.survival_sec.floor() as u32,
            kills: victim.kills,
            buildings_destroyed: victim.buildings_destroyed,
            killer_name,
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
) -> Option<String> {
    let killer = killer_id.and_then(|kid| bases.get_mut(&kid))?;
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
    Some(killer.nickname.clone())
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
        essence_from_special * cascade_mult * ring_mult,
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

fn resolve_destroyed_attractors(
    bases: &mut BTreeMap<u32, PlayerBase>,
    bursts: &mut Vec<RewardBurstEvent>,
    attractors: &mut Vec<Attractor>,
    killers: &BTreeMap<u32, u32>,
    balance: &BalanceConfig,
) {
    let cfg = &balance.pve.attractor;
    for attr in attractors.iter() {
        if attr.hp > 0.0 {
            continue;
        }
        let ring_idx = (attr.ring.min(2)) as usize;
        distribute_pve_reward(
            bases,
            bursts,
            attr.x,
            attr.y,
            &attr.damage_by_player,
            killers.get(&attr.id).copied(),
            attr.max_hp,
            cfg.energy_by_ring[ring_idx],
            cfg.essence_by_ring[ring_idx],
            cfg.score_by_ring[ring_idx],
            balance,
        );
        orders::on_static_destroyed(bases, StaticTargetRef::Attractor(attr.id), attr.x, attr.y);
    }
    attractors.retain(|a| a.hp > 0.0);
}

fn resolve_destroyed_crystals(
    bases: &mut BTreeMap<u32, PlayerBase>,
    bursts: &mut Vec<RewardBurstEvent>,
    crystals: &mut Vec<Crystal>,
    killers: &BTreeMap<u32, u32>,
    balance: &BalanceConfig,
) {
    let cfg = &balance.pve.crystal;
    for crystal in crystals.iter() {
        if crystal.hp > 0.0 {
            continue;
        }
        if let Some(&killer_id) = killers.get(&crystal.id)
            && let Some(killer) = bases.get_mut(&killer_id)
        {
            let (energy, score) = if crystal.is_large {
                (cfg.large_energy, cfg.large_score)
            } else {
                (cfg.small_energy, cfg.small_score)
            };
            killer.grant_reward(crystal.x, crystal.y, energy, 0.0, score, bursts);
        }
        orders::on_static_destroyed(
            bases,
            StaticTargetRef::Crystal(crystal.id),
            crystal.x,
            crystal.y,
        );
    }
    crystals.retain(|c| c.hp > 0.0);
}

/// Распределяет награду за Аттрактор: `75%` по урону среди нанёсших `>= 15% max_hp` + `25%` добившему.
#[allow(clippy::too_many_arguments)]
fn distribute_pve_reward(
    bases: &mut BTreeMap<u32, PlayerBase>,
    bursts: &mut Vec<RewardBurstEvent>,
    x: f32,
    y: f32,
    damage_by_player: &BTreeMap<u32, f32>,
    last_hitter_id: Option<u32>,
    max_hp: f32,
    total_energy: f32,
    total_essence: f32,
    total_score: f32,
    balance: &BalanceConfig,
) {
    let pve = &balance.pve;
    let min_dmg = max_hp * pve.min_damage_share_threshold;
    let qualified: Vec<(u32, f32)> = damage_by_player
        .iter()
        .filter(|&(pid, &dmg)| dmg >= min_dmg && bases.contains_key(pid))
        .map(|(&pid, &dmg)| (pid, dmg))
        .collect();
    let qualified_sum: f32 = qualified.iter().map(|(_, d)| *d).sum();

    if qualified_sum > 0.0 {
        let share_ratio = pve.damage_share_ratio;
        for &(pid, dmg) in &qualified {
            let ratio = share_ratio * (dmg / qualified_sum);
            if let Some(base) = bases.get_mut(&pid) {
                base.grant_reward(
                    x,
                    y,
                    total_energy * ratio,
                    total_essence * ratio,
                    total_score * ratio,
                    bursts,
                );
            }
        }
        if let Some(last_id) = last_hitter_id
            && let Some(base) = bases.get_mut(&last_id)
        {
            let last_ratio = pve.last_hit_share_ratio;
            base.grant_reward(
                x,
                y,
                total_energy * last_ratio,
                total_essence * last_ratio,
                total_score * last_ratio,
                bursts,
            );
        }
    } else if let Some(last_id) = last_hitter_id
        && let Some(base) = bases.get_mut(&last_id)
    {
        base.grant_reward(x, y, total_energy, total_essence, total_score, bursts);
    }
}
