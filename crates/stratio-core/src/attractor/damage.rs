//! Нанесение урона по Аттрактору и расчёт прямых наград при его разрушении.
//! Опирается на docs/architecture.md §9: дележ `75% / 25%` выполняется общей функцией `pve::split_pve_reward`.

use std::collections::BTreeMap;
use std::f32::consts::TAU;

use crate::building::{BuildingKind, ModuleState, TurretMode};
use crate::combat::{self, CoreEvent, DamageSource, HitscanShotEvent, MeleeHitEvent};
use crate::config::BalanceConfig;
use crate::drone::{Drone, DroneKind, DroneState};
use crate::pve::{self, PveRewardPayout};
use crate::world::PlayerBase;

use super::model::Attractor;

/// Применяет урон `raw_damage` от игрока `attacker_id` к Аттрактору.
/// Возвращает фактически нанесённый урон (ограниченный остатком HP).
/// Пока идёт 20-секундный телеграф (`!is_active()`), Аттрактор неуязвим и урон игнорируется.
pub fn apply_damage(attractor: &mut Attractor, attacker_id: u32, raw_damage: f32) -> f32 {
    if !attractor.is_active() || raw_damage <= 0.0 {
        return 0.0;
    }

    // Ограничиваем засчитанный урон оставшимся HP, чтобы оверкилл не завышал долю добившего.
    let dealt = raw_damage.min(attractor.hp);
    attractor.hp = (attractor.hp - dealt).max(0.0);
    *attractor.damage_by_player.entry(attacker_id).or_insert(0.0) += dealt;
    attractor.last_hitter_id = Some(attacker_id);

    dealt
}

/// Вычисляет прямые награды (Энергия, Эссенция, очки) за уничтожение Аттрактора по кольцу `attractor.ring`.
pub fn compute_attractor_rewards(
    attractor: &Attractor,
    balance: &BalanceConfig,
) -> Vec<PveRewardPayout> {
    let cfg = &balance.pve.attractor;
    let ring_idx = (attractor.ring.min(2)) as usize;
    pve::split_pve_reward(
        &attractor.damage_by_player,
        attractor.last_hitter_id,
        attractor.max_hp,
        cfg.energy_by_ring[ring_idx],
        cfg.essence_by_ring[ring_idx],
        cfg.score_by_ring[ring_idx],
        balance,
    )
}

/// Выполняет PvE-бой против активных Аттракторов (свободные Турели, Стрелки, контактный бой
/// Рейдеров/Титанов с отскоком) и начисляет прямые награды при их разрушении.
pub fn step_attractor_combat(
    bases: &mut BTreeMap<u32, PlayerBase>,
    drones: &mut [Drone],
    attractors: &mut Vec<Attractor>,
    shots: &mut Vec<HitscanShotEvent>,
    melee_events: &mut Vec<MeleeHitEvent>,
    balance: &BalanceConfig,
    mut core_events: Option<&mut Vec<CoreEvent>>,
) {
    if !attractors.iter().any(|a| a.is_active()) {
        return;
    }

    // 1. Турели, не стрелявшие по PvP-целям на этом тике (`attack_cooldown_sec <= 0.0`).
    let hex_size = balance.world.hex_size;
    for (&owner_id, base) in bases.iter_mut() {
        let color_id = base.color_id;
        let slots: Vec<_> = base.grid.buildings().keys().copied().collect();
        for slot in slots {
            let (mode, level) = match base.grid.buildings().get(&slot) {
                Some(b)
                    if b.kind == BuildingKind::Turret
                        && b.hp > 0.0 =>
                {
                    match b.state {
                        ModuleState::Turret { mode, cooldown_sec } if cooldown_sec <= 0.0 => {
                            (mode, b.level)
                        }
                        _ => continue,
                    }
                }
                _ => continue,
            };
            let stats = balance.combat.turret_level_stats(mode, level);
            if base.economy.energy < stats.shot_cost {
                continue;
            }
            let (tx, ty) = combat::building_world_pos(base, slot, hex_size);
            let Some(idx) = find_nearest_active_attractor(tx, ty, stats.range, attractors) else {
                continue;
            };

            base.economy.energy = (base.economy.energy - stats.shot_cost).max(0.0);
            if let Some(b) = base.grid.building_mut(slot)
                && let ModuleState::Turret { cooldown_sec, .. } = &mut b.state
            {
                *cooldown_sec = 1.0 / stats.fire_rate.max(0.1);
            }
            let attr = &mut attractors[idx];
            let dealt = apply_damage(attr, owner_id, stats.damage * stats.building_dmg_mult);
            if dealt > 0.0
                && let Some(ev) = core_events.as_deref_mut()
            {
                let source = match mode {
                    TurretMode::Autocannon => DamageSource::TurretAutocannon,
                    TurretMode::Plasma => DamageSource::TurretPlasma,
                    TurretMode::Siege => DamageSource::TurretSiege,
                };
                ev.push(CoreEvent::DamageDealt {
                    attacker_id: owner_id,
                    victim_id: None,
                    source,
                    amount: dealt,
                    target_is_hq: false,
                });
            }
            shots.push(HitscanShotEvent {
                from_x: tx,
                from_y: ty,
                to_x: attr.x,
                to_y: attr.y,
                weapon_type: mode.to_u8(),
                owner_color: color_id,
            });
        }
    }

    // 2. Дроны-Стрелки, не стрелявшие по PvP-целям (`attack_cooldown_sec <= 0.0` и не на марше).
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
        if dealt > 0.0
            && let Some(ev) = core_events.as_deref_mut()
        {
            ev.push(CoreEvent::DamageDealt {
                attacker_id: d.owner_id,
                victim_id: None,
                source: DamageSource::Shooter,
                amount: dealt,
                target_is_hq: false,
            });
        }
        shots.push(HitscanShotEvent {
            from_x: d.x,
            from_y: d.y,
            to_x: attr.x,
            to_y: attr.y,
            weapon_type: 3,
            owner_color,
        });
    }

    // 3. Контактный бой Рейдеров/Титанов и физическое выталкивание всех дронов от Аттрактора.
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

            let (nx, ny) = if dist > 1e-3 {
                (dx / dist, dy / dist)
            } else {
                (1.0, 0.0)
            };
            if dist < min_dist {
                d.x = attr.x + nx * min_dist;
                d.y = attr.y + ny * min_dist;
            }

            if d.kind != DroneKind::Shooter && d.attack_cooldown_sec <= 0.0 {
                // Рейдер наносит 0.45x по укреплённым целям (включая Аттракторы, docs/architecture.md §8).
                let dmg_mult = if d.kind == DroneKind::Raider {
                    balance.combat.raider_fortified_dmg_mult
                } else {
                    1.0
                };
                let dealt = apply_damage(attr, d.owner_id, spec.damage * dmg_mult);
                if dealt > 0.0
                    && let Some(ev) = core_events.as_deref_mut()
                {
                    let source = if d.kind == DroneKind::Titan {
                        DamageSource::Titan
                    } else {
                        DamageSource::Raider
                    };
                    ev.push(CoreEvent::DamageDealt {
                        attacker_id: d.owner_id,
                        victim_id: None,
                        source,
                        amount: dealt,
                        target_is_hq: false,
                    });
                }
                d.attack_cooldown_sec = spec.attack_cooldown_sec;
                d.recoil_vx = nx * spec.bounce_building;
                d.recoil_vy = ny * spec.bounce_building;
                melee_events.push(MeleeHitEvent {
                    drone_id: d.id,
                    dir_u8: encode_dir_u8(-nx, -ny),
                    x: attr.x,
                    y: attr.y,
                });
            } else if spec.coll_bounce_building > 0.0 {
                d.recoil_vx = nx * spec.coll_bounce_building;
                d.recoil_vy = ny * spec.coll_bounce_building;
            }
            break;
        }
    }

    // 4. Начисление прямых наград за разрушенные Аттракторы и их удаление.
    for attr in attractors.iter() {
        if attr.hp > 0.0 {
            continue;
        }
        for payout in compute_attractor_rewards(attr, balance) {
            if let Some(base) = bases.get_mut(&payout.player_id) {
                base.economy.add_energy(payout.energy, &base.grid, balance);
                base.economy.essence += payout.essence;
                base.score += payout.score;
            }
        }
    }
    attractors.retain(|a| a.hp > 0.0);
}

/// Находит индекс ближайшего активного Аттрактора в радиусе `range + attr.radius` от `(x, y)`.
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
        let dx = attr.x - x;
        let dy = attr.y - y;
        let dist_sq = dx * dx + dy * dy;
        if dist_sq <= max_d * max_d && best.is_none_or(|(_, b_sq)| dist_sq < b_sq) {
            best = Some((idx, dist_sq));
        }
    }
    best.map(|(idx, _)| idx)
}

/// Кодирует направление вектора `(dx, dy)` в 1 байт (`0..=255` → `0..2π`) для `MeleeHitEvent`.
fn encode_dir_u8(dx: f32, dy: f32) -> u8 {
    let angle = dy.atan2(dx).rem_euclid(TAU);
    ((angle / TAU) * 256.0) as u8
}
