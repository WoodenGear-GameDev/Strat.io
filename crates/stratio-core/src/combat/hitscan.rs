//! Чистый `hitscan`-бой Турелей (все 3 режима + сплеш Плазмы) и дронов-Стрелков.
//! Опирается на docs/architecture.md §6 и §8: нет `Projectile`, защита от оверкилла по `hp <= 0`.

use std::collections::BTreeMap;

use crate::arena;
use crate::config::BalanceConfig;
use crate::targeting::{self, CombatTarget};
use crate::types::{DroneKind, SlotId, TargetSlot, TurretMode};
use crate::world::{
    CoreEvent, DamageSource, Drone, DroneState, HitscanShotEvent, PlayerBase, SquadTarget,
};

/// Что именно было поражено в `HitAttribution`.
#[derive(Clone, Copy)]
pub(crate) enum HitTarget {
    DamagedDrone,
    KilledDrone(usize),
    DamagedBuilding(TargetSlot),
}

/// Запись об уроне для Фазы 5 (убийца, тревога гарнизона, красный туман, вклад по Ядру Улья).
#[derive(Clone, Copy)]
pub struct HitAttribution {
    pub(crate) attacker_id: u32,
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) target: HitTarget,
    pub(crate) damage: f32,
}

struct ReadyTurret {
    owner_id: u32,
    slot: SlotId,
    mode: TurretMode,
    level: u8,
}

/// Параметры одного `hitscan`-выстрела для применения урона и опционального сплеша.
struct HitscanShotSpec {
    attacker_id: u32,
    source: DamageSource,
    target: CombatTarget,
    base_damage: f32,
    building_dmg_mult: f32,
    splash_radius: f32,
    splash_dmg_ratio: f32,
}

/// Выполняет фазу `hitscan`-стрельбы всех Турелей и дронов-Стрелков на шаге `dt_sec`.
pub(crate) fn step_hitscan(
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
            if let Some((mode, level)) = base.grid.tick_turret_cooldown(slot, dt_sec) {
                ready_turrets.push(ReadyTurret {
                    owner_id,
                    slot,
                    mode,
                    level,
                });
            }
        }
    }

    // 2. Выстрелы готовых Турелей (3 режима + списание Энергии + сплеш Плазмы).
    for turret in ready_turrets {
        let stats = balance.combat.turret_level_stats(turret.mode, turret.level);
        let Some(owner_base) = bases.get(&turret.owner_id) else {
            continue;
        };
        let (tx, ty) = arena::slot_world_pos(
            owner_base.x,
            owner_base.y,
            turret.slot,
            balance.world.hex_size,
        );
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
        if owner_base.economy.energy() < stats.shot_cost {
            if let Some(ev) = events.as_deref_mut() {
                ev.push(CoreEvent::TurretStarved {
                    owner_id: turret.owner_id,
                });
            }
            continue;
        }
        let owner_color = owner_base.color_id;

        if let Some(base) = bases.get_mut(&turret.owner_id) {
            if !base.economy.spend_energy(stats.shot_cost) {
                continue;
            }
            base.grid
                .set_turret_cooldown(turret.slot, 1.0 / stats.fire_rate.max(0.1));
        }

        let source = turret_damage_source(turret.mode);
        let (to_x, to_y) = apply_hitscan_damage(
            HitscanShotSpec {
                attacker_id: turret.owner_id,
                source,
                target,
                base_damage: stats.damage,
                building_dmg_mult: stats.building_dmg_mult,
                splash_radius: stats.splash_radius,
                splash_dmg_ratio: stats.splash_dmg_ratio,
            },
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
            HitscanShotSpec {
                attacker_id: drone.owner_id,
                source: DamageSource::Shooter,
                target,
                base_damage: shooter_spec.damage,
                building_dmg_mult: 1.0,
                splash_radius: 0.0,
                splash_dmg_ratio: 0.0,
            },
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

/// Записывает событие `CoreEvent::DamageDealt` при положительном нанесённом уроне.
pub(crate) fn emit_damage_dealt(
    events: Option<&mut Vec<CoreEvent>>,
    attacker_id: u32,
    victim_id: Option<u32>,
    source: DamageSource,
    amount: f32,
    target_is_hq: bool,
) {
    if amount > 0.0
        && let Some(ev) = events
    {
        ev.push(CoreEvent::DamageDealt {
            attacker_id,
            victim_id,
            source,
            amount,
            target_is_hq,
        });
    }
}

/// Наносит урон дрону `drones[idx]`, пишет `DamageDealt` и при необходимости добавляет `HitAttribution`.
pub(super) fn apply_drone_damage(
    attacker_id: u32,
    source: DamageSource,
    idx: usize,
    raw_damage: f32,
    always_record_hit: bool,
    drones: &mut [Drone],
    hits: &mut Vec<HitAttribution>,
    events: Option<&mut Vec<CoreEvent>>,
) -> (f32, f32) {
    let d = &mut drones[idx];
    let dealt = raw_damage.min(d.hp.max(0.0));
    d.hp = (d.hp - dealt).max(0.0);
    let pos = (d.x, d.y);
    emit_damage_dealt(events, attacker_id, Some(d.owner_id), source, dealt, false);
    if d.hp <= 0.0 || always_record_hit {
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
    }
    pos
}

/// Применяет сплеш Плазменной Турели по вражеским дронам вокруг точки `(cx, cy)`.
/// Общий примитив для `combat/hitscan.rs` и `pve/attractor_combat.rs` (убирает баг отсутствия сплеша по Аттрактору).
#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_turret_splash(
    attacker_id: u32,
    source: DamageSource,
    cx: f32,
    cy: f32,
    splash_radius: f32,
    splash_dmg: f32,
    skip_drone_idx: Option<usize>,
    drones: &mut [Drone],
    hits: &mut Vec<HitAttribution>,
    mut events: Option<&mut Vec<CoreEvent>>,
) {
    if splash_radius <= 0.0 || splash_dmg <= 0.0 {
        return;
    }
    for idx in 0..drones.len() {
        let d = &drones[idx];
        if d.owner_id == attacker_id || d.hp <= 0.0 || skip_drone_idx == Some(idx) {
            continue;
        }
        if (d.x - cx).hypot(d.y - cy) <= splash_radius {
            apply_drone_damage(
                attacker_id,
                source,
                idx,
                splash_dmg,
                false,
                drones,
                hits,
                events.as_deref_mut(),
            );
        }
    }
}

/// Переводит режим Турели в соответствующий источник урона `DamageSource`.
pub(crate) fn turret_damage_source(mode: TurretMode) -> DamageSource {
    match mode {
        TurretMode::Autocannon => DamageSource::TurretAutocannon,
        TurretMode::Plasma => DamageSource::TurretPlasma,
        TurretMode::Siege => DamageSource::TurretSiege,
    }
}

fn apply_hitscan_damage(
    shot: HitscanShotSpec,
    bases: &mut BTreeMap<u32, PlayerBase>,
    drones: &mut [Drone],
    balance: &BalanceConfig,
    hits: &mut Vec<HitAttribution>,
    mut events: Option<&mut Vec<CoreEvent>>,
) -> (f32, f32) {
    let mut skip_drone_idx = None;
    let (to_x, to_y) = match shot.target {
        CombatTarget::DroneIndex(idx) => {
            skip_drone_idx = Some(idx);
            apply_drone_damage(
                shot.attacker_id,
                shot.source,
                idx,
                shot.base_damage,
                true,
                drones,
                hits,
                events.as_deref_mut(),
            )
        }
        CombatTarget::Building(ts) => {
            if let Some(base) = bases.get_mut(&ts.owner_id) {
                let pos = arena::slot_world_pos(base.x, base.y, ts.slot, balance.world.hex_size);
                let (dealt, is_hq) = base
                    .grid
                    .apply_damage(ts.slot, shot.base_damage * shot.building_dmg_mult);
                emit_damage_dealt(
                    events.as_deref_mut(),
                    shot.attacker_id,
                    Some(ts.owner_id),
                    shot.source,
                    dealt,
                    is_hq,
                );
                base.combat.last_attacked_sec = 0.0;
                hits.push(HitAttribution {
                    attacker_id: shot.attacker_id,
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

    if shot.splash_radius > 0.0 && shot.splash_dmg_ratio > 0.0 {
        apply_turret_splash(
            shot.attacker_id,
            shot.source,
            to_x,
            to_y,
            shot.splash_radius,
            shot.base_damage * shot.splash_dmg_ratio,
            skip_drone_idx,
            drones,
            hits,
            events,
        );
    }

    (to_x, to_y)
}
