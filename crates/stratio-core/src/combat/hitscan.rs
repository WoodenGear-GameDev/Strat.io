//! Чистый `hitscan`-бой Турелей (все 3 режима + сплеш Плазмы) и дронов-Стрелков.
//! Опирается на docs/architecture.md §6 и §8: нет `Projectile`, защита от оверкилла по `hp <= 0`.

use std::collections::BTreeMap;

use crate::building::{BuildingKind, ModuleState, SlotId, TurretMode};
use crate::config::BalanceConfig;
use crate::drone::{Drone, DroneKind, DroneState, SquadTarget};
use crate::world::PlayerBase;

use super::state::{CoreEvent, DamageSource};
use super::targeting::{self, CombatTarget, TargetSlot};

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

/// Что именно было поражено в `HitAttribution` (заменяет пару независимых `Option`).
#[derive(Clone, Copy)]
pub enum HitTarget {
    /// Несмертельное попадание по дрону (фиксирует очаг красного тумана).
    DamagedDrone,
    /// Смертельное попадание по дрону (индекс в срезе `drones`).
    KilledDrone(usize),
    /// Попадание по модулю базы (для учёта убийцы и красного тумана).
    DamagedBuilding(TargetSlot),
}

/// Запись об уроне (для определения убийцы, тревоги гарнизона и красного тумана).
#[derive(Clone, Copy)]
pub struct HitAttribution {
    pub attacker_id: u32,
    pub x: f32,
    pub y: f32,
    pub target: HitTarget,
    /// Фактически нанесённый урон зданию (ограниченный остатком HP; для учёта вклада по Ядру Улья).
    pub damage: f32,
}

/// Готовая к выстрелу Турель, собранная за один проход тика перезарядок.
struct ReadyTurret {
    owner_id: u32,
    slot: SlotId,
    mode: TurretMode,
    level: u8,
}

/// Выполняет фазу `hitscan`-стрельбы всех Турелей и дронов-Стрелков на шаге `dt_sec`.
pub fn step_hitscan(
    bases: &mut BTreeMap<u32, PlayerBase>,
    drones: &mut [Drone],
    dt_sec: f32,
    balance: &BalanceConfig,
    mut events: Option<&mut Vec<CoreEvent>>,
) -> (Vec<HitscanShotEvent>, Vec<HitAttribution>) {
    let mut shots = Vec::new();
    let mut hits = Vec::new();

    // 1. За один проход тикаем перезарядку Турелей и собираем готовые к выстрелу.
    let mut ready_turrets: Vec<ReadyTurret> = Vec::new();
    for (&owner_id, base) in bases.iter_mut() {
        let slots: Vec<SlotId> = base.grid.buildings().keys().copied().collect();
        for slot in slots {
            let Some(b) = base.grid.building_mut(slot) else {
                continue;
            };
            if b.hp <= 0.0 {
                continue;
            }
            if let ModuleState::Turret {
                mode,
                ref mut cooldown_sec,
            } = b.state
            {
                *cooldown_sec = (*cooldown_sec - dt_sec).max(0.0);
                if *cooldown_sec <= 0.0 {
                    ready_turrets.push(ReadyTurret {
                        owner_id,
                        slot,
                        mode,
                        level: b.level,
                    });
                }
            }
        }
    }

    // 2. Выстрелы готовых Турелей (3 режима + списание Энергии + сплеш Плазмы).
    for turret in ready_turrets {
        let stats = balance.combat.turret_level_stats(turret.mode, turret.level);
        let Some(owner_base) = bases.get(&turret.owner_id) else {
            continue;
        };
        if owner_base.economy.energy < stats.shot_cost {
            // Внешнюю диагностику «голодания турелей» считаем только при включённом буфере `events`.
            if let Some(ev) = events.as_deref_mut() {
                let (tx, ty) =
                    targeting::building_world_pos(owner_base, turret.slot, balance.world.hex_size);
                if targeting::pick_turret_target(
                    owner_base,
                    tx,
                    ty,
                    stats.range,
                    bases,
                    drones,
                    balance,
                )
                .is_some()
                {
                    ev.push(CoreEvent::TurretStarved {
                        owner_id: turret.owner_id,
                    });
                }
            }
            continue;
        }
        let (tx, ty) = targeting::building_world_pos(owner_base, turret.slot, balance.world.hex_size);
        let owner_color = owner_base.color_id;

        let Some(target) = targeting::pick_turret_target(
            owner_base,
            tx,
            ty,
            stats.range,
            bases,
            drones,
            balance,
        ) else {
            continue;
        };

        if let Some(base) = bases.get_mut(&turret.owner_id) {
            base.economy.energy = (base.economy.energy - stats.shot_cost).max(0.0);
            if let Some(b) = base.grid.building_mut(turret.slot)
                && let ModuleState::Turret {
                    ref mut cooldown_sec,
                    ..
                } = b.state
            {
                *cooldown_sec = 1.0 / stats.fire_rate.max(0.1);
            }
        }

        let source = turret_damage_source(turret.mode);
        let (to_x, to_y) = apply_hitscan_damage(
            turret.owner_id,
            source,
            target,
            stats.damage,
            stats.building_dmg_mult,
            stats.splash_radius,
            stats.splash_dmg_ratio,
            bases,
            drones,
            balance,
            &mut hits,
            events.as_deref_mut(),
        );
        shots.push(HitscanShotEvent {
            from_x: tx,
            from_y: ty,
            to_x,
            to_y,
            weapon_type: turret.mode.to_u8(),
            owner_color,
        });
    }

    // 3. Выстрелы дронов-Стрелков (`DroneKind::Shooter`, кроме состояния `SquadTransit`).
    let shooter_spec = balance.drones.spec(DroneKind::Shooter);
    for idx in 0..drones.len() {
        if drones[idx].kind != DroneKind::Shooter || drones[idx].hp <= 0.0 {
            continue;
        }
        drones[idx].attack_cooldown_sec = (drones[idx].attack_cooldown_sec - dt_sec).max(0.0);
        if drones[idx].attack_cooldown_sec > 0.0 || drones[idx].state == DroneState::SquadTransit {
            continue;
        }

        let drone = drones[idx];
        let owner_color = bases.get(&drone.owner_id).map_or(0, |b| b.color_id);
        let focus = bases.get(&drone.owner_id).and_then(|b| {
            if drone.state.is_squad() {
                match b.squad.order.target() {
                    Some(SquadTarget::Entity {
                        target_player_id,
                        slot,
                        ..
                    }) => Some(TargetSlot {
                        owner_id: target_player_id,
                        slot,
                    }),
                    _ => None,
                }
            } else {
                b.combat.manual_focus
            }
        });

        let Some(target) = targeting::pick_shooter_target(&drone, focus, bases, drones, balance)
        else {
            continue;
        };

        drones[idx].attack_cooldown_sec = shooter_spec.attack_cooldown_sec;
        let (to_x, to_y) = apply_hitscan_damage(
            drone.owner_id,
            DamageSource::Shooter,
            target,
            shooter_spec.damage,
            1.0,
            0.0,
            0.0,
            bases,
            drones,
            balance,
            &mut hits,
            events.as_deref_mut(),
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
    source: DamageSource,
    target: CombatTarget,
    base_damage: f32,
    building_dmg_mult: f32,
    splash_radius: f32,
    splash_dmg_ratio: f32,
    bases: &mut BTreeMap<u32, PlayerBase>,
    drones: &mut [Drone],
    balance: &BalanceConfig,
    hits: &mut Vec<HitAttribution>,
    mut events: Option<&mut Vec<CoreEvent>>,
) -> (f32, f32) {
    let (to_x, to_y) = match target {
        CombatTarget::DroneIndex(idx) => {
            let d = &mut drones[idx];
            let dealt = base_damage.min(d.hp.max(0.0));
            d.hp = (d.hp - dealt).max(0.0);
            let victim_id = d.owner_id;
            let pos = (d.x, d.y);
            if dealt > 0.0
                && let Some(ev) = events.as_deref_mut()
            {
                ev.push(CoreEvent::DamageDealt {
                    attacker_id,
                    victim_id: Some(victim_id),
                    source,
                    amount: dealt,
                    target_is_hq: false,
                });
            }
            hits.push(HitAttribution {
                attacker_id,
                x: pos.0,
                y: pos.1,
                target: if d.hp <= 0.0 {
                    HitTarget::KilledDrone(idx)
                } else {
                    HitTarget::DamagedDrone
                },
                damage: 0.0,
            });
            pos
        }
        CombatTarget::Building(ts) => {
            if let Some(base) = bases.get_mut(&ts.owner_id) {
                let pos = targeting::building_world_pos(base, ts.slot, balance.world.hex_size);
                let (dealt, is_hq) = if let Some(b) = base.grid.building_mut(ts.slot) {
                    let applied = (base_damage * building_dmg_mult).min(b.hp.max(0.0));
                    b.hp = (b.hp - applied).max(0.0);
                    (applied, b.kind == BuildingKind::Hq)
                } else {
                    (0.0, false)
                };
                if dealt > 0.0
                    && let Some(ev) = events.as_deref_mut()
                {
                    ev.push(CoreEvent::DamageDealt {
                        attacker_id,
                        victim_id: Some(ts.owner_id),
                        source,
                        amount: dealt,
                        target_is_hq: is_hq,
                    });
                }
                base.combat.last_attacked_sec = 0.0;
                hits.push(HitAttribution {
                    attacker_id,
                    x: pos.0,
                    y: pos.1,
                    target: HitTarget::DamagedBuilding(ts),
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
                let applied = splash_dmg.min(d.hp.max(0.0));
                d.hp = (d.hp - applied).max(0.0);
                if applied > 0.0
                    && let Some(ev) = events.as_deref_mut()
                {
                    ev.push(CoreEvent::DamageDealt {
                        attacker_id,
                        victim_id: Some(d.owner_id),
                        source,
                        amount: applied,
                        target_is_hq: false,
                    });
                }
                if d.hp <= 0.0 {
                    hits.push(HitAttribution {
                        attacker_id,
                        x: d.x,
                        y: d.y,
                        target: HitTarget::KilledDrone(idx),
                        damage: 0.0,
                    });
                }
            }
        }
    }

    (to_x, to_y)
}

/// Переводит режим Турели в соответствующий источник урона `DamageSource`.
fn turret_damage_source(mode: TurretMode) -> DamageSource {
    match mode {
        TurretMode::Autocannon => DamageSource::TurretAutocannon,
        TurretMode::Plasma => DamageSource::TurretPlasma,
        TurretMode::Siege => DamageSource::TurretSiege,
    }
}
