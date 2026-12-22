//! Контактный бой Рейдера и Титана (`docs/architecture.md` §8).

use std::collections::BTreeMap;
use std::f32::consts::TAU;

use crate::arena;
use crate::config::BalanceConfig;
use crate::spatial::{QueryStamp, SpatialGrid};
use crate::targeting::{self, ArmorClass, StaticTarget};
use stratio_types::DroneKind;
use crate::world::{CoreEvent, DamageSource, Drone, MeleeHitEvent, PlayerBase};

use super::hitscan::{
    HitAttribution, StaticDamageHit, apply_drone_damage, apply_static_damage,
};

const MELEE_CONTACT_GAP_PX: f32 = 4.0;

struct MeleePairHit {
    attacker_idx: usize,
    victim_idx: usize,
    nx: f32,
    ny: f32,
}

/// Выполняет фазу контактного боя Рейдеров и Титанов (симметричный размен по дронам и удар по статичным целям).
#[allow(clippy::too_many_arguments)]
pub(crate) fn step_melee(
    bases: &BTreeMap<u32, PlayerBase>,
    drones: &mut [Drone],
    static_targets: &mut [StaticTarget],
    drone_grid: &SpatialGrid<usize>,
    static_grid: &SpatialGrid<usize>,
    stamp: &mut QueryStamp,
    query_buf: &mut Vec<usize>,
    balance: &BalanceConfig,
    mut core_events: Option<&mut Vec<CoreEvent>>,
) -> (Vec<MeleeHitEvent>, Vec<HitAttribution>, Vec<StaticDamageHit>) {
    let mut events = Vec::new();
    let mut hits = Vec::new();
    let mut static_hits = Vec::new();

    step_drone_vs_drone_melee(
        bases,
        drones,
        drone_grid,
        stamp,
        query_buf,
        balance,
        &mut events,
        &mut hits,
        core_events.as_deref_mut(),
    );
    step_drone_vs_static_melee(
        bases,
        drones,
        static_targets,
        static_grid,
        stamp,
        query_buf,
        balance,
        &mut events,
        &mut static_hits,
        core_events,
    );

    (events, hits, static_hits)
}

#[allow(clippy::too_many_arguments)]
fn step_drone_vs_drone_melee(
    bases: &BTreeMap<u32, PlayerBase>,
    drones: &mut [Drone],
    drone_grid: &SpatialGrid<usize>,
    stamp: &mut QueryStamp,
    query_buf: &mut Vec<usize>,
    balance: &BalanceConfig,
    events: &mut Vec<MeleeHitEvent>,
    hits: &mut Vec<HitAttribution>,
    mut core_events: Option<&mut Vec<CoreEvent>>,
) {
    let len = drones.len();
    for i in 0..len {
        if drones[i].hp <= 0.0 {
            continue;
        }
        let spec_i = balance.drones.spec(drones[i].kind);
        drone_grid.query_circle_stamped(
            drones[i].x,
            drones[i].y,
            spec_i.radius + MELEE_CONTACT_GAP_PX,
            stamp,
            query_buf,
        );
        for &j in query_buf.iter() {
            if j <= i {
                continue;
            }
            if drones[i].hp <= 0.0 {
                break;
            }
            if drones[j].hp <= 0.0 || drones[i].owner_id == drones[j].owner_id {
                continue;
            }
            let spec_j = balance.drones.spec(drones[j].kind);
            let dx = drones[j].x - drones[i].x;
            let dy = drones[j].y - drones[i].y;
            let dist = dx.hypot(dy);
            if dist > spec_i.radius + spec_j.radius + MELEE_CONTACT_GAP_PX {
                continue;
            }

            let i_can_hit = drones[i].kind != DroneKind::Shooter
                && drones[i].attack_cooldown_sec <= 0.0
                && targeting::drone_combat_mode(&drones[i], bases, balance).allows_drone_hit();
            let j_can_hit = drones[j].kind != DroneKind::Shooter
                && drones[j].attack_cooldown_sec <= 0.0
                && targeting::drone_combat_mode(&drones[j], bases, balance).allows_drone_hit();

            let (nx, ny) = arena::safe_unit_dir(dx, dy, dist);
            if i_can_hit {
                apply_melee_drone_hit(
                    MeleePairHit {
                        attacker_idx: i,
                        victim_idx: j,
                        nx,
                        ny,
                    },
                    drones,
                    balance,
                    events,
                    hits,
                    core_events.as_deref_mut(),
                );
            }
            if j_can_hit {
                apply_melee_drone_hit(
                    MeleePairHit {
                        attacker_idx: j,
                        victim_idx: i,
                        nx: -nx,
                        ny: -ny,
                    },
                    drones,
                    balance,
                    events,
                    hits,
                    core_events.as_deref_mut(),
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn step_drone_vs_static_melee(
    bases: &BTreeMap<u32, PlayerBase>,
    drones: &mut [Drone],
    static_targets: &mut [StaticTarget],
    static_grid: &SpatialGrid<usize>,
    stamp: &mut QueryStamp,
    query_buf: &mut Vec<usize>,
    balance: &BalanceConfig,
    events: &mut Vec<MeleeHitEvent>,
    static_hits: &mut Vec<StaticDamageHit>,
    mut core_events: Option<&mut Vec<CoreEvent>>,
) {
    for d in drones.iter_mut() {
        if d.hp <= 0.0 || d.kind == DroneKind::Shooter {
            continue;
        }
        let spec = balance.drones.spec(d.kind);
        let mode = targeting::drone_combat_mode(d, bases, balance);

        static_grid.query_circle_stamped(
            d.x,
            d.y,
            spec.radius + MELEE_CONTACT_GAP_PX,
            stamp,
            query_buf,
        );
        let mut best_hit: Option<(usize, f32, f32, f32, f32, f32)> = None;
        for &idx in query_buf.iter() {
            let target = &static_targets[idx];
            if target.hp <= 0.0 || target.owner_id == Some(d.owner_id) || target.shielded {
                continue;
            }
            let dx = d.x - target.x;
            let dy = d.y - target.y;
            let dist = dx.hypot(dy);
            let min_dist = spec.radius + target.radius;
            let gap = dist - min_dist;
            if gap > MELEE_CONTACT_GAP_PX {
                continue;
            }
            if best_hit.is_none_or(|(_, best_gap, _, _, _, _)| gap < best_gap) {
                best_hit = Some((idx, gap, dx, dy, dist, min_dist));
            }
        }

        let Some((best_idx, _, dx, dy, dist, min_dist)) = best_hit else {
            continue;
        };
        let target = &mut static_targets[best_idx];
        let (nx, ny) = arena::safe_unit_dir(dx, dy, dist);
        if dist < min_dist {
            d.x = target.x + nx * min_dist;
            d.y = target.y + ny * min_dist;
        }
        if d.attack_cooldown_sec <= 0.0 && mode.allows_static_hit(target.target_ref) {
            let raw_damage = spec.damage * raider_armor_mult(d.kind, target.armor, balance);
            let (hit_x, hit_y) = apply_static_damage(
                d.owner_id,
                melee_damage_source(d.kind),
                raw_damage,
                target,
                static_hits,
                core_events.as_deref_mut(),
            );
            d.attack_cooldown_sec = spec.attack_cooldown_sec;
            events.push(MeleeHitEvent {
                drone_id: d.id,
                dir_u8: encode_dir_u8(-nx, -ny),
                x: hit_x,
                y: hit_y,
            });
        }
    }
}

/// Кодирует направление вектора `(dx, dy)` в 1 байт (`0..=255` → `0..2π`) для `MeleeHitEvent`.
fn encode_dir_u8(dx: f32, dy: f32) -> u8 {
    let angle = dy.atan2(dx).rem_euclid(TAU);
    ((angle / TAU) * 256.0).round() as u8
}

fn apply_melee_drone_hit(
    hit: MeleePairHit,
    drones: &mut [Drone],
    balance: &BalanceConfig,
    events: &mut Vec<MeleeHitEvent>,
    hits: &mut Vec<HitAttribution>,
    core_events: Option<&mut Vec<CoreEvent>>,
) {
    let attacker_id = drones[hit.attacker_idx].owner_id;
    let attacker_kind = drones[hit.attacker_idx].kind;
    let spec = balance.drones.spec(attacker_kind);

    drones[hit.attacker_idx].attack_cooldown_sec = spec.attack_cooldown_sec;
    let (hit_x, hit_y) = apply_drone_damage(
        attacker_id,
        melee_damage_source(attacker_kind),
        hit.victim_idx,
        spec.damage,
        true,
        drones,
        hits,
        core_events,
    );

    events.push(MeleeHitEvent {
        drone_id: drones[hit.attacker_idx].id,
        dir_u8: encode_dir_u8(hit.nx, hit.ny),
        x: hit_x,
        y: hit_y,
    });
}

fn raider_armor_mult(drone_kind: DroneKind, armor: ArmorClass, balance: &BalanceConfig) -> f32 {
    if drone_kind != DroneKind::Raider {
        return 1.0;
    }
    match armor {
        ArmorClass::Fortified => balance.combat.raider_fortified_dmg_mult,
        ArmorClass::Generator => balance.combat.raider_generator_dmg_mult,
        ArmorClass::Light => 1.0,
    }
}

fn melee_damage_source(kind: DroneKind) -> DamageSource {
    match kind {
        DroneKind::Titan => DamageSource::Titan,
        DroneKind::Raider => DamageSource::Raider,
        DroneKind::Shooter => DamageSource::Shooter,
    }
}
