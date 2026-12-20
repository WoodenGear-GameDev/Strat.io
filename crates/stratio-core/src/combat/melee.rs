//! Контактный бой Рейдера и Титана с гибридным отскоком (`docs/architecture.md` §8).

use std::collections::BTreeMap;
use std::f32::consts::TAU;

use crate::arena;
use crate::config::BalanceConfig;
use crate::targeting::{self, ArmorClass, StaticTarget};
use crate::types::DroneKind;
use crate::world::{CoreEvent, DamageSource, Drone, MeleeHitEvent, PlayerBase};

use super::hitscan::{HitAttribution, StaticDamageHit, apply_drone_damage, emit_damage_dealt};

/// Параметры контактного удара одного дрона по другому.
struct MeleePairHit {
    attacker_idx: usize,
    victim_idx: usize,
    nx: f32,
    ny: f32,
}

/// Выполняет фазу контактного боя Рейдеров и Титанов (удар по дронам и статичным целям + отскок).
/// Не зависит от доменных типов статичных целей — возвращает `StaticDamageHit` для Фазы 5.
pub(crate) fn step_melee(
    bases: &BTreeMap<u32, PlayerBase>,
    drones: &mut [Drone],
    static_targets: &mut [StaticTarget],
    dt_sec: f32,
    balance: &BalanceConfig,
    mut core_events: Option<&mut Vec<CoreEvent>>,
) -> (Vec<MeleeHitEvent>, Vec<HitAttribution>, Vec<StaticDamageHit>) {
    let mut events = Vec::new();
    let mut hits = Vec::new();
    let mut static_hits = Vec::new();

    for d in drones.iter_mut() {
        if d.kind != DroneKind::Shooter {
            d.attack_cooldown_sec = (d.attack_cooldown_sec - dt_sec).max(0.0);
        }
    }

    step_drone_vs_drone_melee(bases, drones, balance, &mut events, &mut hits, core_events.as_deref_mut());
    step_drone_vs_static_melee(
        bases,
        drones,
        static_targets,
        balance,
        &mut events,
        &mut static_hits,
        core_events,
    );

    (events, hits, static_hits)
}

fn step_drone_vs_drone_melee(
    bases: &BTreeMap<u32, PlayerBase>,
    drones: &mut [Drone],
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

            let (nx, ny) = arena::safe_unit_dir(dx, dy, dist);
            if drones[i].kind != DroneKind::Shooter
                && drones[i].attack_cooldown_sec <= 0.0
                && targeting::drone_combat_mode(&drones[i], bases, balance).allows_drone_hit()
            {
                apply_melee_drone_hit(
                    MeleePairHit { attacker_idx: i, victim_idx: j, nx, ny },
                    drones,
                    balance,
                    events,
                    hits,
                    core_events.as_deref_mut(),
                );
            }
            if drones[j].hp > 0.0
                && drones[j].kind != DroneKind::Shooter
                && drones[j].attack_cooldown_sec <= 0.0
                && targeting::drone_combat_mode(&drones[j], bases, balance).allows_drone_hit()
            {
                apply_melee_drone_hit(
                    MeleePairHit { attacker_idx: j, victim_idx: i, nx: -nx, ny: -ny },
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

fn step_drone_vs_static_melee(
    bases: &BTreeMap<u32, PlayerBase>,
    drones: &mut [Drone],
    static_targets: &mut [StaticTarget],
    balance: &BalanceConfig,
    events: &mut Vec<MeleeHitEvent>,
    static_hits: &mut Vec<StaticDamageHit>,
    mut core_events: Option<&mut Vec<CoreEvent>>,
) {
    for d in drones.iter_mut() {
        if d.hp <= 0.0 {
            continue;
        }
        let spec = balance.drones.spec(d.kind);
        let attacker_is_hive = bases.get(&d.owner_id).is_some_and(|b| b.is_hive());
        let mode = targeting::drone_combat_mode(d, bases, balance);

        // Выбираем ближайшую по поверхности контактирующую цель (`min(dist - min_dist)`),
        // чтобы дрон не бил заднее здание или соседний ромб-Генератор «сквозь» переднее.
        let mut best_hit: Option<(usize, f32, f32, f32, f32, f32)> = None;
        for (idx, target) in static_targets.iter().enumerate() {
            // Пропускаем мёртвые, свои здания и защищённые щитом (Улей пробивает щиты игроков).
            if target.hp <= 0.0
                || target.owner_id == Some(d.owner_id)
                || (target.shielded && !attacker_is_hive)
            {
                continue;
            }
            let dx = d.x - target.x;
            let dy = d.y - target.y;
            let dist = dx.hypot(dy);
            let min_dist = spec.radius + target.radius;
            let gap = dist - min_dist;
            if gap > 2.0 {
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
        let is_attack = d.kind != DroneKind::Shooter
            && d.attack_cooldown_sec <= 0.0
            && mode.allows_static_hit(target.target_ref);
        if is_attack {
            let dmg_mult = raider_armor_mult(d.kind, target.armor, balance);
            let raw_damage = spec.damage * dmg_mult;
            let dealt = raw_damage.min(target.hp.max(0.0));
            target.hp = (target.hp - dealt).max(0.0);
            emit_damage_dealt(
                core_events.as_deref_mut(),
                d.owner_id,
                target.owner_id,
                melee_damage_source(d.kind),
                dealt,
                target.is_hq,
            );
            static_hits.push(StaticDamageHit {
                attacker_id: d.owner_id,
                target: target.target_ref,
                x: target.x,
                y: target.y,
                damage: dealt,
            });
        }
        apply_melee_static_recoil(d, spec, nx, ny, target.x, target.y, is_attack, events);
    }
}

/// Применяет КД, импульс отскока и событие `MeleeHitEvent` при контакте дрона со статичной целью.
#[allow(clippy::too_many_arguments)]
fn apply_melee_static_recoil(
    d: &mut Drone,
    spec: &crate::config::DroneSpec,
    nx: f32,
    ny: f32,
    hit_x: f32,
    hit_y: f32,
    is_attack: bool,
    events: &mut Vec<MeleeHitEvent>,
) {
    if is_attack {
        d.attack_cooldown_sec = spec.attack_cooldown_sec;
        d.recoil_vx = nx * spec.bounce_building;
        d.recoil_vy = ny * spec.bounce_building;
        events.push(MeleeHitEvent {
            drone_id: d.id,
            dir_u8: encode_dir_u8(-nx, -ny),
            x: hit_x,
            y: hit_y,
        });
    } else if spec.coll_bounce_building > 0.0 {
        d.recoil_vx = nx * spec.coll_bounce_building;
        d.recoil_vy = ny * spec.coll_bounce_building;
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
    let victim_kind = drones[hit.victim_idx].kind;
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

    let attacker_mult = titan_recoil_mult(attacker_kind, victim_kind, balance);
    let victim_mult = titan_recoil_mult(victim_kind, attacker_kind, balance);
    drones[hit.attacker_idx].recoil_vx = -hit.nx * spec.recoil_unit * attacker_mult;
    drones[hit.attacker_idx].recoil_vy = -hit.ny * spec.recoil_unit * attacker_mult;
    drones[hit.victim_idx].recoil_vx = hit.nx * spec.recoil_unit * victim_mult;
    drones[hit.victim_idx].recoil_vy = hit.ny * spec.recoil_unit * victim_mult;

    events.push(MeleeHitEvent {
        drone_id: drones[hit.attacker_idx].id,
        dir_u8: encode_dir_u8(hit.nx, hit.ny),
        x: hit_x,
        y: hit_y,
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
