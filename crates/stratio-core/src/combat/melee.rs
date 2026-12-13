//! Контактный бой Рейдера и Титана с гибридным отскоком (docs/architecture.md §8).
//! Сервер выдаёт короткий импульс `recoil_vel` (с массой Титана `0.45 / 1.45`)
//! и компактное событие `MeleeHitEvent { drone_id, dir_u8 }` для резкой клиентской анимации.

use std::collections::HashMap;
use std::f32::consts::TAU;

use crate::building::BuildingKind;
use crate::config::BalanceConfig;
use crate::drone::{Drone, DroneKind};
use crate::grid;
use crate::world::PlayerBase;

use super::hitscan::HitAttribution;
use super::targeting;

/// Одноразовое событие контактного удара для резкого клиентского рывка/искр.
#[derive(Clone, Copy)]
pub struct MeleeHitEvent {
    pub drone_id: u32,
    /// Направление удара, закодированное в 1 байт (`0..=255` → `0..2π`).
    pub dir_u8: u8,
    pub x: f32,
    pub y: f32,
}

/// Выполняет фазу контактного боя Рейдеров и Титанов (удар по дронам и зданиям + отскок).
pub fn step_melee(
    bases: &mut HashMap<u32, PlayerBase>,
    drones: &mut [Drone],
    dt_sec: f32,
    balance: &BalanceConfig,
) -> (Vec<MeleeHitEvent>, Vec<HitAttribution>) {
    let mut events = Vec::new();
    let mut hits = Vec::new();

    // 1. Тикаем перезарядку ближнего боя у всех Рейдеров и Титанов.
    for d in drones.iter_mut() {
        if d.kind != DroneKind::Shooter {
            d.attack_cooldown_sec = (d.attack_cooldown_sec - dt_sec).max(0.0);
        }
    }

    // 2. Контактный бой дрон ↔ дрон (разные владельцы).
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
                apply_melee_drone_hit(i, j, nx, ny, drones, balance, &mut events, &mut hits);
            }
            if drones[j].hp > 0.0
                && drones[j].kind != DroneKind::Shooter
                && drones[j].attack_cooldown_sec <= 0.0
            {
                apply_melee_drone_hit(j, i, -nx, -ny, drones, balance, &mut events, &mut hits);
            }
        }
    }

    // 3. Контактный бой и столкновение дрон ↔ вражеское здание.
    let hex_size = balance.world.hex_size;
    for d in drones.iter_mut() {
        if d.hp <= 0.0 {
            continue;
        }
        let spec = balance.drones.spec(d.kind);
        let mut hit_building = false;

        for (&other_id, other_base) in bases.iter_mut() {
            if other_id == d.owner_id || other_base.has_shield() {
                continue;
            }
            let welzl = grid::open_hexes_enclosing_circle(other_base.grid.open_hexes(), hex_size);
            if (other_base.x + welzl.x - d.x).hypot(other_base.y + welzl.y - d.y)
                > welzl.radius + spec.radius + 36.0
            {
                continue;
            }

            let slots: Vec<_> = other_base.grid.buildings().keys().copied().collect();
            for slot in slots {
                let Some(b) = other_base.grid.buildings().get(&slot) else {
                    continue;
                };
                if b.hp <= 0.0 {
                    continue;
                }
                let b_kind = b.kind;
                let b_radius = balance.buildings.spec(b_kind).radius;
                let (bx, by) = targeting::building_world_pos(other_base, slot, hex_size);
                let dx = d.x - bx;
                let dy = d.y - by;
                let dist = dx.hypot(dy);
                let min_dist = spec.radius + b_radius;
                if dist > min_dist + 2.0 {
                    continue;
                }

                let (nx, ny) = if dist > 1e-3 {
                    (dx / dist, dy / dist)
                } else {
                    (1.0, 0.0)
                };

                // Выносим дрона на край модуля, чтобы не проникал внутрь стен.
                if dist < min_dist {
                    d.x = bx + nx * min_dist;
                    d.y = by + ny * min_dist;
                }

                if d.kind != DroneKind::Shooter && d.attack_cooldown_sec <= 0.0 {
                    let dmg_mult = raider_building_mult(d.kind, b_kind, balance);
                    let dealt = if let Some(bm) = other_base.grid.building_mut(slot) {
                        let applied = (spec.damage * dmg_mult).min(bm.hp.max(0.0));
                        bm.hp = (bm.hp - applied).max(0.0);
                        applied
                    } else {
                        0.0
                    };
                    other_base.last_attacked_sec = 0.0;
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
                        killed_drone_idx: None,
                        damaged_building: Some((other_id, slot)),
                        damage: dealt,
                    });
                } else if spec.coll_bounce_building > 0.0 {
                    d.recoil_vx = nx * spec.coll_bounce_building;
                    d.recoil_vy = ny * spec.coll_bounce_building;
                }

                hit_building = true;
                break;
            }
            if hit_building {
                break;
            }
        }
    }

    (events, hits)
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
) {
    let attacker_kind = drones[attacker_idx].kind;
    let victim_kind = drones[victim_idx].kind;
    let spec = balance.drones.spec(attacker_kind);

    drones[attacker_idx].attack_cooldown_sec = spec.attack_cooldown_sec;
    drones[victim_idx].hp = (drones[victim_idx].hp - spec.damage).max(0.0);

    // Сохраняем множитель массы Титана (`0.45` для самого Титана / `1.45` против Титана).
    let attacker_self_mult = if attacker_kind == DroneKind::Titan {
        balance.combat.titan_self_recoil_mult
    } else if victim_kind == DroneKind::Titan {
        balance.combat.titan_vs_enemy_recoil_mult
    } else {
        1.0
    };
    let victim_push_mult = if victim_kind == DroneKind::Titan {
        balance.combat.titan_self_recoil_mult
    } else if attacker_kind == DroneKind::Titan {
        balance.combat.titan_vs_enemy_recoil_mult
    } else {
        1.0
    };

    drones[attacker_idx].recoil_vx = -nx * spec.recoil_unit * attacker_self_mult;
    drones[attacker_idx].recoil_vy = -ny * spec.recoil_unit * attacker_self_mult;
    drones[victim_idx].recoil_vx = nx * spec.recoil_unit * victim_push_mult;
    drones[victim_idx].recoil_vy = ny * spec.recoil_unit * victim_push_mult;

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
        killed_drone_idx: if drones[victim_idx].hp <= 0.0 {
            Some(victim_idx)
        } else {
            None
        },
        damaged_building: None,
        damage: 0.0,
    });
}

/// Множители контактного урона Рейдера (`0.45x` по Ядру/Турели/Узлу, `1.70x` по Генератору, `1.0x` остальные).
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

fn encode_dir_u8(dx: f32, dy: f32) -> u8 {
    let mut angle = dy.atan2(dx);
    if angle < 0.0 {
        angle += TAU;
    }
    ((angle / TAU) * 256.0).round() as u8
}
