//! Чистый `hitscan`-бой Турелей (все 3 режима + сплеш Плазмы) и дронов-Стрелков.
//! Опирается на docs/architecture.md §6 и §8: нет `Projectile`, защита от оверкилла по `hp <= 0`.

use std::collections::HashMap;

use crate::building::{BuildingKind, SlotId};
use crate::config::BalanceConfig;
use crate::drone::{Drone, DroneKind, DroneRole, SquadTarget};
use crate::world::PlayerBase;

use super::targeting::{self, CombatTarget};

/// Одноразовое событие `hitscan`-выстрела для отрисовки трассера на клиенте.
/// `weapon_type`: `0` Автопушка, `1` Плазма, `2` Осадная, `3` Стрелок.
#[derive(Clone, Copy)]
pub struct HitscanShotEvent {
    pub from_x: f32,
    pub from_y: f32,
    pub to_x: f32,
    pub to_y: f32,
    pub weapon_type: u8,
    pub owner_color: u8,
}

/// Запись об уроне (для привязки последнего убийцы, тревоги гарнизона и красного тумана).
#[derive(Clone, Copy)]
pub struct HitAttribution {
    pub attacker_id: u32,
    pub x: f32,
    pub y: f32,
    pub killed_drone_idx: Option<usize>,
    pub damaged_building: Option<(u32, SlotId)>,
    /// Фактически нанесённый урон зданию (ограниченный остатком HP; для учёта вклада по Ядру Улья).
    pub damage: f32,
}

/// Выполняет фазу `hitscan`-стрельбы всех Турелей и дронов-Стрелков на шаге `dt_sec`.
pub fn step_hitscan(
    bases: &mut HashMap<u32, PlayerBase>,
    drones: &mut [Drone],
    dt_sec: f32,
    balance: &BalanceConfig,
) -> (Vec<HitscanShotEvent>, Vec<HitAttribution>) {
    let mut shots = Vec::new();
    let mut hits = Vec::new();

    // 1. Тикаем перезарядку всех Турелей и собираем готовые к выстрелу.
    let mut ready_turrets: Vec<(u32, SlotId, u8, u8)> = Vec::new();
    for (&owner_id, base) in bases.iter_mut() {
        for (&slot, b) in base.grid.buildings().iter() {
            if b.kind == BuildingKind::Turret && b.hp > 0.0 {
                ready_turrets.push((owner_id, slot, b.turret_mode, b.level));
            }
        }
    }

    for &(owner_id, slot, _, _) in &ready_turrets {
        if let Some(base) = bases.get_mut(&owner_id)
            && let Some(b) = base.grid.building_mut(slot)
        {
            b.attack_cooldown_sec = (b.attack_cooldown_sec - dt_sec).max(0.0);
        }
    }

    // 2. Выстрелы готовых Турелей (3 режима + списание Энергии + сплеш Плазмы).
    for (owner_id, slot, mode, level) in ready_turrets {
        let stats = balance.combat.turret_level_stats(mode, level);
        let (tx, ty, owner_color, can_fire) = match bases.get(&owner_id) {
            Some(base) => {
                let b = match base.grid.buildings().get(&slot) {
                    Some(b) if b.hp > 0.0 && b.attack_cooldown_sec <= 0.0 => b,
                    _ => continue,
                };
                let _ = b;
                let (wx, wy) = targeting::building_world_pos(base, slot, balance.world.hex_size);
                (wx, wy, base.color_id, base.economy.energy >= stats.shot_cost)
            }
            None => continue,
        };
        if !can_fire {
            continue;
        }

        let Some(owner_base) = bases.get(&owner_id) else {
            continue;
        };
        let (target_opt, new_breach) = targeting::pick_turret_target(
            owner_id,
            owner_base,
            tx,
            ty,
            stats.range,
            bases,
            drones,
            balance,
        );
        let Some(target) = target_opt else {
            continue;
        };

        if let Some(base) = bases.get_mut(&owner_id) {
            base.economy.energy = (base.economy.energy - stats.shot_cost).max(0.0);
            if let Some(breach) = new_breach {
                base.shared_breach_target = Some(breach);
            }
            if let Some(b) = base.grid.building_mut(slot) {
                b.attack_cooldown_sec = 1.0 / stats.fire_rate.max(0.1);
            }
        }

        let (to_x, to_y) = apply_hitscan_damage(
            owner_id,
            target,
            stats.damage,
            stats.building_dmg_mult,
            stats.splash_radius,
            stats.splash_dmg_ratio,
            bases,
            drones,
            balance,
            &mut hits,
        );
        shots.push(HitscanShotEvent {
            from_x: tx,
            from_y: ty,
            to_x,
            to_y,
            weapon_type: mode,
            owner_color,
        });
    }

    // 3. Выстрелы дронов-Стрелков (`DroneKind::Shooter`).
    let shooter_spec = balance.drones.spec(DroneKind::Shooter);
    for idx in 0..drones.len() {
        if drones[idx].kind != DroneKind::Shooter || drones[idx].hp <= 0.0 {
            continue;
        }
        drones[idx].attack_cooldown_sec = (drones[idx].attack_cooldown_sec - dt_sec).max(0.0);
        if drones[idx].attack_cooldown_sec > 0.0 || drones[idx].en_route_manual {
            continue;
        }

        let drone = drones[idx];
        let owner_color = bases.get(&drone.owner_id).map_or(0, |b| b.color_id);
        let focus = bases.get(&drone.owner_id).and_then(|b| {
            if drone.role == DroneRole::Squad {
                match b.squad_target {
                    SquadTarget::Entity {
                        target_player_id,
                        slot,
                        ..
                    } => Some((target_player_id, slot)),
                    _ => None,
                }
            } else {
                b.manual_focus
            }
        });

        let Some(target) = targeting::pick_shooter_target(&drone, focus, bases, drones, balance)
        else {
            continue;
        };

        drones[idx].attack_cooldown_sec = shooter_spec.attack_cooldown_sec;
        let (to_x, to_y) = apply_hitscan_damage(
            drone.owner_id,
            target,
            shooter_spec.damage,
            1.0,
            0.0,
            0.0,
            bases,
            drones,
            balance,
            &mut hits,
        );
        shots.push(HitscanShotEvent {
            from_x: drone.x,
            from_y: drone.y,
            to_x,
            to_y,
            weapon_type: 3,
            owner_color,
        });
    }

    (shots, hits)
}

#[allow(clippy::too_many_arguments)]
fn apply_hitscan_damage(
    attacker_id: u32,
    target: CombatTarget,
    base_damage: f32,
    building_dmg_mult: f32,
    splash_radius: f32,
    splash_dmg_ratio: f32,
    bases: &mut HashMap<u32, PlayerBase>,
    drones: &mut [Drone],
    balance: &BalanceConfig,
    hits: &mut Vec<HitAttribution>,
) -> (f32, f32) {
    let (to_x, to_y) = match target {
        CombatTarget::DroneIndex(idx) => {
            let d = &mut drones[idx];
            d.hp = (d.hp - base_damage).max(0.0);
            let pos = (d.x, d.y);
            hits.push(HitAttribution {
                attacker_id,
                x: pos.0,
                y: pos.1,
                killed_drone_idx: if d.hp <= 0.0 { Some(idx) } else { None },
                damaged_building: None,
                damage: 0.0,
            });
            pos
        }
        CombatTarget::Building { owner_id, slot } => {
            if let Some(base) = bases.get_mut(&owner_id) {
                let pos = targeting::building_world_pos(base, slot, balance.world.hex_size);
                let dealt = if let Some(b) = base.grid.building_mut(slot) {
                    let applied = (base_damage * building_dmg_mult).min(b.hp.max(0.0));
                    b.hp = (b.hp - applied).max(0.0);
                    applied
                } else {
                    0.0
                };
                base.last_attacked_sec = 0.0;
                hits.push(HitAttribution {
                    attacker_id,
                    x: pos.0,
                    y: pos.1,
                    killed_drone_idx: None,
                    damaged_building: Some((owner_id, slot)),
                    damage: dealt,
                });
                pos
            } else {
                (0.0, 0.0)
            }
        }
    };

    // Сплеш Плазмы (`45%` урона по вражеским дронам в радиусе `32/38` px).
    if splash_radius > 0.0 && splash_dmg_ratio > 0.0 {
        let splash_dmg = base_damage * splash_dmg_ratio;
        for (idx, d) in drones.iter_mut().enumerate() {
            if d.owner_id == attacker_id || d.hp <= 0.0 {
                continue;
            }
            if matches!(target, CombatTarget::DroneIndex(t_idx) if t_idx == idx) {
                continue;
            }
            if (d.x - to_x).hypot(d.y - to_y) <= splash_radius {
                d.hp = (d.hp - splash_dmg).max(0.0);
                if d.hp <= 0.0 {
                    hits.push(HitAttribution {
                        attacker_id,
                        x: d.x,
                        y: d.y,
                        killed_drone_idx: Some(idx),
                        damaged_building: None,
                        damage: 0.0,
                    });
                }
            }
        }
    }

    (to_x, to_y)
}
