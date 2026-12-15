//! PvE-бой против активных Аттракторов и начисление прямых наград `75% / 25%`.
//! Переиспользует `combat::{apply_turret_splash, turret_damage_source, encode_dir_u8}`,
//! сохраняя границу владения Dev 3 (`pve/`) без дублирования боевой механики сплеша.

use std::collections::BTreeMap;

use crate::arena;
use crate::building::ModuleState;
use crate::combat::{self, HitAttribution};
use crate::config::BalanceConfig;
use crate::targeting::{self, DroneCombatMode};
use crate::types::{BuildingKind, DroneKind};
use crate::world::{
    Attractor, CoreEvent, DamageSource, Drone, HitscanShotEvent, MeleeHitEvent, PlayerBase,
};

use super::rewards;

/// Выполняет PvE-бой против активных Аттракторов (Турели со сплешем Плазмы, Стрелки, Рейдеры/Титаны)
/// и начисляет прямые награды при их разрушении.
#[allow(clippy::too_many_arguments)]
pub(crate) fn step_attractor_combat(
    bases: &mut BTreeMap<u32, PlayerBase>,
    drones: &mut [Drone],
    attractors: &mut Vec<Attractor>,
    shots: &mut Vec<HitscanShotEvent>,
    melee_events: &mut Vec<MeleeHitEvent>,
    hits: &mut Vec<HitAttribution>,
    balance: &BalanceConfig,
    mut core_events: Option<&mut Vec<CoreEvent>>,
) {
    if !attractors.iter().any(|a| a.is_active()) {
        return;
    }

    step_turrets_vs_attractors(
        bases,
        drones,
        attractors,
        shots,
        hits,
        balance,
        core_events.as_deref_mut(),
    );
    step_shooters_vs_attractors(
        bases,
        drones,
        attractors,
        shots,
        balance,
        core_events.as_deref_mut(),
    );
    step_melee_vs_attractors(
        bases,
        drones,
        attractors,
        melee_events,
        balance,
        core_events.as_deref_mut(),
    );
    resolve_destroyed_attractors(bases, attractors, balance);
}

fn step_turrets_vs_attractors(
    bases: &mut BTreeMap<u32, PlayerBase>,
    drones: &mut [Drone],
    attractors: &mut [Attractor],
    shots: &mut Vec<HitscanShotEvent>,
    hits: &mut Vec<HitAttribution>,
    balance: &BalanceConfig,
    mut core_events: Option<&mut Vec<CoreEvent>>,
) {
    let hex_size = balance.world.hex_size;
    for (&owner_id, base) in bases.iter_mut() {
        let color_id = base.color_id;
        let slots: Vec<_> = base.grid.buildings().keys().copied().collect();
        for slot in slots {
            let Some((mode, level)) = ready_turret_info(base, slot) else {
                continue;
            };
            let stats = balance.combat.turret_level_stats(mode, level);
            if base.economy.energy() < stats.shot_cost {
                continue;
            }
            let (tx, ty) = arena::slot_world_pos(base.x, base.y, slot, hex_size);
            let Some(idx) = find_nearest_active_attractor(tx, ty, stats.range, attractors) else {
                continue;
            };
            if !base.economy.spend_energy(stats.shot_cost) {
                continue;
            }
            base.grid.set_turret_cooldown(slot, 1.0 / stats.fire_rate.max(0.1));

            let source = combat::turret_damage_source(mode);
            let attr = &mut attractors[idx];
            let (ax, ay) = (attr.x, attr.y);
            let dealt = apply_damage(attr, owner_id, stats.damage * stats.building_dmg_mult);
            combat::emit_damage_dealt(core_events.as_deref_mut(), owner_id, None, source, dealt, false);
            if stats.splash_radius > 0.0 && stats.splash_dmg_ratio > 0.0 {
                combat::apply_turret_splash(
                    owner_id,
                    source,
                    ax,
                    ay,
                    stats.splash_radius,
                    stats.damage * stats.splash_dmg_ratio,
                    None,
                    drones,
                    hits,
                    core_events.as_deref_mut(),
                );
            }
            shots.push(HitscanShotEvent {
                from_x: tx,
                from_y: ty,
                to_x: ax,
                to_y: ay,
                weapon_type: mode.to_u8(),
                owner_color: color_id,
            });
        }
    }
}

fn ready_turret_info(base: &PlayerBase, slot: crate::types::SlotId) -> Option<(crate::types::TurretMode, u8)> {
    let b = base.grid.buildings().get(&slot)?;
    if b.kind != BuildingKind::Turret || b.hp <= 0.0 {
        return None;
    }
    match b.state {
        ModuleState::Turret { mode, cooldown_sec } if cooldown_sec <= 0.0 => Some((mode, b.level)),
        _ => None,
    }
}

fn step_shooters_vs_attractors(
    bases: &BTreeMap<u32, PlayerBase>,
    drones: &mut [Drone],
    attractors: &mut [Attractor],
    shots: &mut Vec<HitscanShotEvent>,
    balance: &BalanceConfig,
    mut core_events: Option<&mut Vec<CoreEvent>>,
) {
    let shooter_spec = balance.drones.spec(DroneKind::Shooter);
    for d in drones.iter_mut() {
        if d.kind != DroneKind::Shooter || d.hp <= 0.0 || d.attack_cooldown_sec > 0.0 {
            continue;
        }
        let idx = match targeting::drone_combat_mode(d, bases, balance) {
            DroneCombatMode::Attractor(id) => {
                find_specific_active_attractor(d.x, d.y, shooter_spec.range, id, attractors)
            }
            DroneCombatMode::PointReady => {
                find_nearest_active_attractor(d.x, d.y, shooter_spec.range, attractors)
            }
            _ => None,
        };
        let Some(idx) = idx else {
            continue;
        };

        let owner_color = bases.get(&d.owner_id).map_or(0, |b| b.color_id);
        d.attack_cooldown_sec = shooter_spec.attack_cooldown_sec;
        let attr = &mut attractors[idx];
        let dealt = apply_damage(attr, d.owner_id, shooter_spec.damage);
        combat::emit_damage_dealt(
            core_events.as_deref_mut(),
            d.owner_id,
            None,
            DamageSource::Shooter,
            dealt,
            false,
        );
        shots.push(HitscanShotEvent {
            from_x: d.x,
            from_y: d.y,
            to_x: attr.x,
            to_y: attr.y,
            weapon_type: 3,
            owner_color,
        });
    }
}

fn step_melee_vs_attractors(
    bases: &BTreeMap<u32, PlayerBase>,
    drones: &mut [Drone],
    attractors: &mut [Attractor],
    melee_events: &mut Vec<MeleeHitEvent>,
    balance: &BalanceConfig,
    mut core_events: Option<&mut Vec<CoreEvent>>,
) {
    for d in drones.iter_mut() {
        if d.hp <= 0.0 {
            continue;
        }
        let spec = balance.drones.spec(d.kind);
        let Some((attr, nx, ny)) = push_drone_from_attractor(d, spec.radius, attractors) else {
            continue;
        };
        let mode = targeting::drone_combat_mode(d, bases, balance);
        let is_attack = d.kind != DroneKind::Shooter
            && d.attack_cooldown_sec <= 0.0
            && mode.allows_attractor_hit(attr.id);
        if is_attack {
            let dmg_mult = if d.kind == DroneKind::Raider {
                balance.combat.raider_fortified_dmg_mult
            } else {
                1.0
            };
            let dealt = apply_damage(attr, d.owner_id, spec.damage * dmg_mult);
            combat::emit_damage_dealt(
                core_events.as_deref_mut(),
                d.owner_id,
                None,
                combat::melee_damage_source(d.kind),
                dealt,
                false,
            );
        }
        combat::apply_melee_static_recoil(d, spec, nx, ny, attr.x, attr.y, is_attack, melee_events);
    }
}

fn push_drone_from_attractor<'a>(
    d: &mut Drone,
    drone_radius: f32,
    attractors: &'a mut [Attractor],
) -> Option<(&'a mut Attractor, f32, f32)> {
    for attr in attractors.iter_mut() {
        if !attr.is_active() {
            continue;
        }
        let dx = d.x - attr.x;
        let dy = d.y - attr.y;
        let dist = dx.hypot(dy);
        let min_dist = drone_radius + attr.radius;
        if dist > min_dist + 2.0 {
            continue;
        }
        let (nx, ny) = arena::safe_unit_dir(dx, dy, dist);
        if dist < min_dist {
            d.x = attr.x + nx * min_dist;
            d.y = attr.y + ny * min_dist;
        }
        return Some((attr, nx, ny));
    }
    None
}

fn resolve_destroyed_attractors(
    bases: &mut BTreeMap<u32, PlayerBase>,
    attractors: &mut Vec<Attractor>,
    balance: &BalanceConfig,
) {
    let cfg = &balance.pve.attractor;
    for attr in attractors.iter() {
        if attr.hp > 0.0 {
            continue;
        }
        let ring_idx = (attr.ring.min(2)) as usize;
        rewards::distribute_pve_reward(
            bases,
            &attr.damage_by_player,
            attr.last_hitter_id,
            attr.max_hp,
            cfg.energy_by_ring[ring_idx],
            cfg.essence_by_ring[ring_idx],
            cfg.score_by_ring[ring_idx],
            balance,
        );
    }
    attractors.retain(|a| a.hp > 0.0);
}

fn apply_damage(attractor: &mut Attractor, attacker_id: u32, raw_damage: f32) -> f32 {
    if !attractor.is_active() || raw_damage <= 0.0 {
        return 0.0;
    }
    let dealt = raw_damage.min(attractor.hp);
    attractor.hp = (attractor.hp - dealt).max(0.0);
    *attractor.damage_by_player.entry(attacker_id).or_insert(0.0) += dealt;
    attractor.last_hitter_id = Some(attacker_id);
    dealt
}

fn find_specific_active_attractor(
    x: f32,
    y: f32,
    range: f32,
    attractor_id: u32,
    attractors: &[Attractor],
) -> Option<usize> {
    attractors.iter().enumerate().find_map(|(idx, attr)| {
        if attr.id != attractor_id || !attr.is_active() {
            return None;
        }
        let max_d = range + attr.radius;
        let dist_sq = (attr.x - x).powi(2) + (attr.y - y).powi(2);
        (dist_sq <= max_d * max_d).then_some(idx)
    })
}

fn find_nearest_active_attractor(
    x: f32,
    y: f32,
    range: f32,
    attractors: &[Attractor],
) -> Option<usize> {
    let mut best: Option<(usize, f32)> = None;
    for (idx, attr) in attractors.iter().enumerate() {
        if !attr.is_active() {
            continue;
        }
        let max_d = range + attr.radius;
        let dist_sq = (attr.x - x).powi(2) + (attr.y - y).powi(2);
        if dist_sq <= max_d * max_d && best.is_none_or(|(_, b_sq)| dist_sq < b_sq) {
            best = Some((idx, dist_sq));
        }
    }
    best.map(|(idx, _)| idx)
}
