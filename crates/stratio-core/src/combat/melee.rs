//! Контактный бой Рейдера и Титана с гибридным отскоком (`docs/architecture.md` §8).

use std::collections::BTreeMap;
use std::f32::consts::TAU;

use crate::arena;
use crate::config::BalanceConfig;
use crate::types::{BuildingKind, DroneKind, TargetSlot};
use crate::world::{CoreEvent, DamageSource, Drone, MeleeHitEvent, PlayerBase};

use super::hitscan::{HitAttribution, HitTarget};

/// Выполняет фазу контактного боя Рейдеров и Титанов (удар по дронам и зданиям + отскок).
pub(crate) fn step_melee(
    bases: &mut BTreeMap<u32, PlayerBase>,
    drones: &mut [Drone],
    dt_sec: f32,
    balance: &BalanceConfig,
    mut core_events: Option<&mut Vec<CoreEvent>>,
) -> (Vec<MeleeHitEvent>, Vec<HitAttribution>) {
    let mut events = Vec::new();
    let mut hits = Vec::new();

    for d in drones.iter_mut() {
        if d.kind != DroneKind::Shooter {
            d.attack_cooldown_sec = (d.attack_cooldown_sec - dt_sec).max(0.0);
        }
    }

    // Контактный бой дрон ↔ дрон (разные владельцы).
    let len = drones.len();
    for i in 0..len {
        if drones[i].hp <= 0.0 {
            continue;
        }
        let spec_i = balance.drones.spec(drones[i].kind);
        for j in (i + 1)..len {
            if drones[j].hp <= 0.0 || drones[i].owner_id == drones[j].owner_id {
                continue;
            }
            let spec_j = balance.drones.spec(drones[j].kind);
            let dx = drones[j].x - drones[i].x;
            let dy = drones[j].y - drones[i].y;
            let dist = dx.hypot(dy);
            if dist > spec_i.radius + spec_j.radius + 1.5 {
                continue;
            }

            let (nx, ny) = if dist > 1e-3 {
                (dx / dist, dy / dist)
            } else {
                (1.0, 0.0)
            };

            if drones[i].kind != DroneKind::Shooter && drones[i].attack_cooldown_sec <= 0.0 {
                apply_melee_drone_hit(
                    i,
                    j,
                    nx,
                    ny,
                    drones,
                    balance,
                    &mut events,
                    &mut hits,
                    core_events.as_deref_mut(),
                );
            }
            if drones[j].hp > 0.0
                && drones[j].kind != DroneKind::Shooter
                && drones[j].attack_cooldown_sec <= 0.0
            {
                apply_melee_drone_hit(
                    j,
                    i,
                    -nx,
                    -ny,
                    drones,
                    balance,
                    &mut events,
                    &mut hits,
                    core_events.as_deref_mut(),
                );
            }
        }
    }

    // Контактный бой и столкновение дрон ↔ вражеское здание.
    let hex_size = balance.world.hex_size;
    for d in drones.iter_mut() {
        if d.hp <= 0.0 {
            continue;
        }
        let spec = balance.drones.spec(d.kind);
        let attacker_is_hive = bases.get(&d.owner_id).is_some_and(|b| b.is_hive());

        for (&other_id, other_base) in bases.iter_mut() {
            // Дроны Улья пробивают щиты игроков (`docs/architecture.md` §7).
            if other_id == d.owner_id || (other_base.combat.has_shield() && !attacker_is_hive) {
                continue;
            }
            let welzl = other_base.grid.welzl();
            if (other_base.x + welzl.x - d.x).hypot(other_base.y + welzl.y - d.y)
                > welzl.radius + spec.radius + 36.0
            {
                continue;
            }

            let mut collision = None;
            for (&slot, b) in other_base.grid.buildings() {
                if b.hp <= 0.0 {
                    continue;
                }
                let b_radius = balance.buildings.spec(b.kind).radius;
                let (bx, by) = arena::slot_world_pos(other_base.x, other_base.y, slot, hex_size);
                let dx = d.x - bx;
                let dy = d.y - by;
                let dist = dx.hypot(dy);
                let min_dist = spec.radius + b_radius;
                if dist <= min_dist + 2.0 {
                    let (nx, ny) = if dist > 1e-3 {
                        (dx / dist, dy / dist)
                    } else {
                        (1.0, 0.0)
                    };
                    collision = Some((slot, b.kind, bx, by, nx, ny, dist, min_dist));
                    break;
                }
            }

            let Some((slot, b_kind, bx, by, nx, ny, dist, min_dist)) = collision else {
                continue;
            };

            if dist < min_dist {
                d.x = bx + nx * min_dist;
                d.y = by + ny * min_dist;
            }

            if d.kind != DroneKind::Shooter && d.attack_cooldown_sec <= 0.0 {
                let dmg_mult = raider_building_mult(d.kind, b_kind, balance);
                let (dealt, is_hq) = other_base.grid.apply_damage(slot, spec.damage * dmg_mult);
                if dealt > 0.0
                    && let Some(ev) = core_events.as_deref_mut()
                {
                    ev.push(CoreEvent::DamageDealt {
                        attacker_id: d.owner_id,
                        victim_id: Some(other_id),
                        source: melee_damage_source(d.kind),
                        amount: dealt,
                        target_is_hq: is_hq,
                    });
                }
                other_base.combat.last_attacked_sec = 0.0;
                d.attack_cooldown_sec = spec.attack_cooldown_sec;
                d.recoil_vx = nx * spec.bounce_building;
                d.recoil_vy = ny * spec.bounce_building;

                events.push(MeleeHitEvent {
                    drone_id: d.id,
                    dir_u8: encode_dir_u8(-nx, -ny),
                    x: bx,
                    y: by,
                });
                hits.push(HitAttribution {
                    attacker_id: d.owner_id,
                    x: bx,
                    y: by,
                    target: HitTarget::DamagedBuilding(TargetSlot {
                        owner_id: other_id,
                        slot,
                    }),
                    damage: dealt,
                });
            } else if spec.coll_bounce_building > 0.0 {
                d.recoil_vx = nx * spec.coll_bounce_building;
                d.recoil_vy = ny * spec.coll_bounce_building;
            }
            break;
        }
    }

    (events, hits)
}

/// Кодирует направление вектора `(dx, dy)` в 1 байт (`0..=255` → `0..2π`) для `MeleeHitEvent`.
pub(crate) fn encode_dir_u8(dx: f32, dy: f32) -> u8 {
    let angle = dy.atan2(dx).rem_euclid(TAU);
    ((angle / TAU) * 256.0).round() as u8
}

#[allow(clippy::too_many_arguments)]
fn apply_melee_drone_hit(
    attacker_idx: usize,
    victim_idx: usize,
    nx: f32,
    ny: f32,
    drones: &mut [Drone],
    balance: &BalanceConfig,
    events: &mut Vec<MeleeHitEvent>,
    hits: &mut Vec<HitAttribution>,
    core_events: Option<&mut Vec<CoreEvent>>,
) {
    let attacker_kind = drones[attacker_idx].kind;
    let victim_kind = drones[victim_idx].kind;
    let spec = balance.drones.spec(attacker_kind);

    drones[attacker_idx].attack_cooldown_sec = spec.attack_cooldown_sec;
    let dealt = spec.damage.min(drones[victim_idx].hp.max(0.0));
    drones[victim_idx].hp = (drones[victim_idx].hp - dealt).max(0.0);
    if dealt > 0.0
        && let Some(ev) = core_events
    {
        ev.push(CoreEvent::DamageDealt {
            attacker_id: drones[attacker_idx].owner_id,
            victim_id: Some(drones[victim_idx].owner_id),
            source: melee_damage_source(attacker_kind),
            amount: dealt,
            target_is_hq: false,
        });
    }

    let attacker_mult = titan_recoil_mult(attacker_kind, victim_kind, balance);
    let victim_mult = titan_recoil_mult(victim_kind, attacker_kind, balance);

    drones[attacker_idx].recoil_vx = -nx * spec.recoil_unit * attacker_mult;
    drones[attacker_idx].recoil_vy = -ny * spec.recoil_unit * attacker_mult;
    drones[victim_idx].recoil_vx = nx * spec.recoil_unit * victim_mult;
    drones[victim_idx].recoil_vy = ny * spec.recoil_unit * victim_mult;

    let hit_x = drones[victim_idx].x;
    let hit_y = drones[victim_idx].y;
    events.push(MeleeHitEvent {
        drone_id: drones[attacker_idx].id,
        dir_u8: encode_dir_u8(nx, ny),
        x: hit_x,
        y: hit_y,
    });
    hits.push(HitAttribution {
        attacker_id: drones[attacker_idx].owner_id,
        x: hit_x,
        y: hit_y,
        target: if drones[victim_idx].hp <= 0.0 {
            HitTarget::KilledDrone(victim_idx)
        } else {
            HitTarget::DamagedDrone
        },
        damage: 0.0,
    });
}

fn titan_recoil_mult(self_kind: DroneKind, other_kind: DroneKind, balance: &BalanceConfig) -> f32 {
    if self_kind == DroneKind::Titan {
        balance.combat.titan_self_recoil_mult
    } else if other_kind == DroneKind::Titan {
        balance.combat.titan_vs_enemy_recoil_mult
    } else {
        1.0
    }
}

fn raider_building_mult(drone_kind: DroneKind, b_kind: BuildingKind, balance: &BalanceConfig) -> f32 {
    if drone_kind != DroneKind::Raider {
        return 1.0;
    }
    match b_kind {
        BuildingKind::Hq | BuildingKind::Turret | BuildingKind::Node => {
            balance.combat.raider_fortified_dmg_mult
        }
        BuildingKind::Generator => balance.combat.raider_generator_dmg_mult,
        BuildingKind::Barracks | BuildingKind::Engine => 1.0,
    }
}

fn melee_damage_source(kind: DroneKind) -> DamageSource {
    match kind {
        DroneKind::Titan => DamageSource::Titan,
        DroneKind::Raider => DamageSource::Raider,
        DroneKind::Shooter => DamageSource::Shooter,
    }
}
