//! PvE-бой против активных Аттракторов и начисление прямых наград `75% / 25%`.
//! Переиспользует `combat::{apply_turret_splash, turret_damage_source, encode_dir_u8}`,
//! сохраняя границу владения Dev 3 (`pve/`) без дублирования боевой механики сплеша.

use std::collections::BTreeMap;

use crate::arena;
use crate::building::ModuleState;
use crate::combat::{self, HitAttribution};
use crate::config::BalanceConfig;
use crate::types::{BuildingKind, DroneKind};
use crate::world::{
    Attractor, CoreEvent, DamageSource, Drone, DroneState, HitscanShotEvent, MeleeHitEvent,
    PlayerBase,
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

    // 1. Турели, не стрелявшие по PvP-целям на этом тике.
    let hex_size = balance.world.hex_size;
    for (&owner_id, base) in bases.iter_mut() {
        let color_id = base.color_id;
        let slots: Vec<_> = base.grid.buildings().keys().copied().collect();
        for slot in slots {
            let (mode, level) = match base.grid.buildings().get(&slot) {
                Some(b) if b.kind == BuildingKind::Turret && b.hp > 0.0 => match b.state {
                    ModuleState::Turret { mode, cooldown_sec } if cooldown_sec <= 0.0 => {
                        (mode, b.level)
                    }
                    _ => continue,
                },
                _ => continue,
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
            base.grid
                .set_turret_cooldown(slot, 1.0 / stats.fire_rate.max(0.1));

            let source = combat::turret_damage_source(mode);
            let attr = &mut attractors[idx];
            let (ax, ay) = (attr.x, attr.y);
            let dealt = apply_damage(attr, owner_id, stats.damage * stats.building_dmg_mult);
            combat::emit_damage_dealt(core_events.as_deref_mut(), owner_id, None, source, dealt, false);
            // Общий сплеш Плазменной Турели по вражеским дронам вокруг Аттрактора.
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

    // 2. Дроны-Стрелки, не стрелявшие по PvP-целям.
    let shooter_spec = balance.drones.spec(DroneKind::Shooter);
    for d in drones.iter_mut() {
        if d.kind != DroneKind::Shooter
            || d.hp <= 0.0
            || d.attack_cooldown_sec > 0.0
            || d.state == DroneState::SquadTransit
        {
            continue;
        }
        let Some(idx) = find_nearest_active_attractor(d.x, d.y, shooter_spec.range, attractors)
        else {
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

    // 3. Контактный бой Рейдеров/Титанов и выталкивание дронов от Аттрактора.
    for d in drones.iter_mut() {
        if d.hp <= 0.0 {
            continue;
        }
        let spec = balance.drones.spec(d.kind);
        for attr in attractors.iter_mut() {
            if !attr.is_active() {
                continue;
            }
            let dx = d.x - attr.x;
            let dy = d.y - attr.y;
            let dist = dx.hypot(dy);
            let min_dist = spec.radius + attr.radius;
            if dist > min_dist + 2.0 {
                continue;
            }

            let (nx, ny) = arena::safe_unit_dir(dx, dy, dist);
            if dist < min_dist {
                d.x = attr.x + nx * min_dist;
                d.y = attr.y + ny * min_dist;
            }

            if d.kind != DroneKind::Shooter && d.attack_cooldown_sec <= 0.0 {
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
                combat::apply_melee_static_recoil(d, spec, nx, ny, attr.x, attr.y, true, melee_events);
            } else {
                combat::apply_melee_static_recoil(d, spec, nx, ny, attr.x, attr.y, false, melee_events);
            }
            break;
        }
    }

    // 4. Начисление прямых наград за разрушенные Аттракторы и их удаление.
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
