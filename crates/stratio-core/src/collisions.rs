//! Единый слой круговых коллизий поверх `SpatialGrid<usize>` и `arena::circle_overlap` (`docs/architecture.md` §8).
//! Сами игровые сущности (`Drone`, `Crystal`, `Attractor`, `PlayerBase`, `Building`) не изменяются:
//! все буферы (`collider_items`, `collider_deltas`, `query_buf`, `stamp`) переиспользуются из `SpatialScratch`.

use std::collections::BTreeMap;

use crate::arena;
use crate::config::BalanceConfig;
use crate::movement;
use crate::spatial::{Collider, ColliderKind, SpatialScratch};
use crate::world::{Attractor, Crystal, Drone, PlayerBase};

/// Дополнительный радиус отталкивающего щита базы сверх `zone_radius` (`px`).
pub const SHIELD_PUSH_EXTRA_RADIUS: f32 = 18.0;
/// Интенсивность мягкого расталкивания дронов и кристаллов (`1/с`).
const SEPARATION_PUSH_PER_SEC: f32 = 6.0;
/// Максимальная скорость плавного выталкивания кристалла из-под диска базы или Аттрактора (`px/с`).
const CRYSTAL_PUSH_SPEED_PX_PER_SEC: f32 = 240.0;
/// Минимальный зазор сверх радиуса активного щита базы (`px`).
const SHIELD_PUSH_EPS_PX: f32 = 1.0;

/// Режим разрешения пересечения двух коллайдеров.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CollisionMode {
    /// Плавное упругое расталкивание (базы, рой дронов, кристаллы).
    Soft,
    /// Жёсткое выталкивание из преграды (здания, Аттракторы, активные щиты).
    Hard,
}

/// Разрешает пересечения баз друг с другом и с активными Аттракторами.
/// Вызывается внутри `movement::step_base_movements` строго ДО `carry_patrol_drones`,
/// чтобы гарнизон переносился вместе со скользящей базой.
pub(crate) fn resolve_base_collisions(
    bases: &mut BTreeMap<u32, PlayerBase>,
    attractors: &[Attractor],
    scratch: &mut SpatialScratch,
    dt_sec: f32,
    balance: &BalanceConfig,
) {
    if dt_sec <= 0.0 || bases.is_empty() {
        return;
    }

    scratch.collider_base_ids.clear();
    scratch.collider_items.clear();

    for (&id, base) in bases.iter() {
        let base_idx = scratch.collider_base_ids.len();
        scratch.collider_base_ids.push(id);
        let is_static = base.motion.is_teleporting();
        for disk in movement::collect_base_disks(id, base.x, base.y, &base.grid, balance) {
            scratch.collider_items.push(Collider {
                x: disk.x,
                y: disk.y,
                radius: disk.radius,
                owner_id: Some(id),
                kind: ColliderKind::BaseDisk,
                is_static,
                entity_idx: base_idx,
            });
        }
    }

    for (idx, attr) in attractors.iter().enumerate() {
        if !attr.is_active() {
            continue;
        }
        scratch.collider_items.push(Collider {
            x: attr.x,
            y: attr.y,
            radius: attr.radius,
            owner_id: None,
            kind: ColliderKind::Attractor,
            is_static: true,
            entity_idx: idx,
        });
    }

    solve_colliders(scratch, dt_sec, balance);
    for (c, &(dx, dy)) in scratch
        .collider_items
        .iter()
        .zip(scratch.collider_deltas.iter())
    {
        if c.kind == ColliderKind::BaseDisk
            && !c.is_static
            && (dx != 0.0 || dy != 0.0)
            && let Some(base) = bases.get_mut(&scratch.collider_base_ids[c.entity_idx])
        {
            base.x += dx;
            base.y += dy;
        }
    }
}

/// Разрешает все коллизии юнитов и кристаллов за один проход в конце `tick::phase_movement`:
/// `Drone ↔ Drone/Building/Attractor/Shield`, `Crystal ↔ Crystal/BaseDisk/Attractor`,
/// плюс финальный зажим баз, дронов и кристаллов по `balance.world.map_radius`.
pub(crate) fn resolve_unit_collisions(
    bases: &mut BTreeMap<u32, PlayerBase>,
    drones: &mut [Drone],
    attractors: &[Attractor],
    crystals: &mut [Crystal],
    scratch: &mut SpatialScratch,
    dt_sec: f32,
    balance: &BalanceConfig,
) {
    if dt_sec <= 0.0 {
        return;
    }

    let hex_size = balance.world.hex_size;
    let shield_extra = SHIELD_PUSH_EXTRA_RADIUS + SHIELD_PUSH_EPS_PX;
    scratch.collider_items.clear();

    // 1. Динамичные объекты: дроны и кристаллы.
    for (idx, d) in drones.iter().enumerate() {
        if d.hp <= 0.0 {
            continue;
        }
        scratch.collider_items.push(Collider {
            x: d.x,
            y: d.y,
            radius: balance.drones.spec(d.kind).radius,
            owner_id: Some(d.owner_id),
            kind: ColliderKind::Drone,
            is_static: false,
            entity_idx: idx,
        });
    }
    for (idx, c) in crystals.iter().enumerate() {
        if c.hp <= 0.0 {
            continue;
        }
        scratch.collider_items.push(Collider {
            x: c.x,
            y: c.y,
            radius: c.radius,
            owner_id: None,
            kind: ColliderKind::Crystal,
            is_static: false,
            entity_idx: idx,
        });
    }

    // 2. Статичные препятствия: диски баз, модули, активные щиты и Аттракторы.
    for (&id, base) in bases.iter() {
        for disk in movement::collect_base_disks(id, base.x, base.y, &base.grid, balance) {
            scratch.collider_items.push(Collider {
                x: disk.x,
                y: disk.y,
                radius: disk.radius,
                owner_id: Some(id),
                kind: ColliderKind::BaseDisk,
                is_static: true,
                entity_idx: 0,
            });
        }
        for (&slot, b) in base.grid.buildings() {
            if b.hp <= 0.0 {
                continue;
            }
            let (bx, by) = arena::slot_world_pos(base.x, base.y, slot, hex_size);
            scratch.collider_items.push(Collider {
                x: bx,
                y: by,
                radius: balance.buildings.spec(b.kind).radius,
                owner_id: Some(id),
                kind: ColliderKind::Building,
                is_static: true,
                entity_idx: 0,
            });
        }
        if base.combat.has_shield() {
            scratch.collider_items.push(Collider {
                x: base.x,
                y: base.y,
                radius: arena::zone_radius(base.grid.hq_level(), balance) + shield_extra,
                owner_id: Some(id),
                kind: ColliderKind::Shield,
                is_static: true,
                entity_idx: 0,
            });
        }
    }
    for (idx, attr) in attractors.iter().enumerate() {
        if !attr.is_active() {
            continue;
        }
        scratch.collider_items.push(Collider {
            x: attr.x,
            y: attr.y,
            radius: attr.radius,
            owner_id: None,
            kind: ColliderKind::Attractor,
            is_static: true,
            entity_idx: idx,
        });
    }

    solve_colliders(scratch, dt_sec, balance);
    let max_crystal_step = CRYSTAL_PUSH_SPEED_PX_PER_SEC * dt_sec;

    for (c, &(dx, dy)) in scratch
        .collider_items
        .iter()
        .zip(scratch.collider_deltas.iter())
    {
        if dx == 0.0 && dy == 0.0 {
            continue;
        }
        match c.kind {
            ColliderKind::Drone => {
                let d = &mut drones[c.entity_idx];
                d.x += dx;
                d.y += dy;
            }
            ColliderKind::Crystal => {
                let crystal = &mut crystals[c.entity_idx];
                let len = dx.hypot(dy);
                if len > max_crystal_step && len > 1e-4 {
                    let scale = max_crystal_step / len;
                    crystal.x += dx * scale;
                    crystal.y += dy * scale;
                } else {
                    crystal.x += dx;
                    crystal.y += dy;
                }
            }
            ColliderKind::BaseDisk
            | ColliderKind::Building
            | ColliderKind::Shield
            | ColliderKind::Attractor => {}
        }
    }

    // Финальный зажим всех баз, дронов и кристаллов внутри арены `map_radius`.
    let map_radius = balance.world.map_radius;
    for base in bases.values_mut() {
        let max_r = (map_radius - arena::zone_radius(base.grid.hq_level(), balance)).max(1.0);
        (base.x, base.y) = arena::clamp_to_radius(base.x, base.y, max_r);
    }
    for d in drones.iter_mut() {
        let max_r = (map_radius - balance.drones.spec(d.kind).radius).max(1.0);
        (d.x, d.y) = arena::clamp_to_radius(d.x, d.y, max_r);
    }
    for c in crystals.iter_mut() {
        let max_r = (map_radius - c.radius).max(1.0);
        (c.x, c.y) = arena::clamp_to_radius(c.x, c.y, max_r);
    }
}

/// Единая таблица правил столкновений между двумя коллайдерами (`Soft`, `Hard` или игнор).
fn collision_mode(a: &Collider, b: &Collider) -> Option<CollisionMode> {
    if a.is_static && b.is_static {
        return None;
    }
    if a.kind == ColliderKind::Drone && b.kind == ColliderKind::Drone {
        return Some(CollisionMode::Soft);
    }
    if a.owner_id.is_some() && a.owner_id == b.owner_id {
        return None;
    }
    use ColliderKind::*;
    match (a.kind, b.kind) {
        (BaseDisk, BaseDisk) | (Crystal, Crystal) => Some(CollisionMode::Soft),
        (BaseDisk, Attractor)
        | (Attractor, BaseDisk)
        | (Crystal, BaseDisk | Attractor)
        | (BaseDisk | Attractor, Crystal)
        | (Drone, Building | Attractor | Shield)
        | (Building | Attractor | Shield, Drone) => Some(CollisionMode::Hard),
        _ => None,
    }
}

/// Вычисляет суммарные сдвиги `scratch.collider_deltas` за один детерминированный проход по `SpatialGrid` со `stamp`.
fn solve_colliders(scratch: &mut SpatialScratch, dt_sec: f32, balance: &BalanceConfig) {
    let colliders = &scratch.collider_items;
    let grid = &mut scratch.colliders;
    grid.clear();
    for (i, c) in colliders.iter().enumerate() {
        grid.insert(i, c.x, c.y, c.radius);
    }

    let deltas = &mut scratch.collider_deltas;
    deltas.clear();
    deltas.resize(colliders.len(), (0.0_f32, 0.0_f32));

    let stamp = &mut scratch.stamp;
    let candidates = &mut scratch.query_buf;

    for i in 0..colliders.len() {
        let a = colliders[i];
        if a.is_static {
            continue;
        }
        grid.query_circle_stamped(a.x, a.y, a.radius, stamp, candidates);
        for &j in candidates.iter() {
            let b = colliders[j];
            // Для пары двух динамичных объектов проверяем строго `j > i` (ровно 1 раз);
            // статичный `b` в верхнем цикле пропускается, поэтому пара `(dynamic, static)` тоже идёт 1 раз.
            if !b.is_static && j <= i {
                continue;
            }
            let Some(mode) = collision_mode(&a, &b) else {
                continue;
            };
            let Some((nx, ny, overlap)) =
                arena::circle_overlap(b.x, b.y, a.x, a.y, a.radius + b.radius)
            else {
                continue;
            };

            let push = compute_push(mode, &a, &b, overlap, dt_sec, balance);
            match (a.is_static, b.is_static) {
                (true, true) => {}
                (true, false) => {
                    deltas[j].0 += nx * push;
                    deltas[j].1 += ny * push;
                }
                (false, true) => {
                    deltas[i].0 -= nx * push;
                    deltas[i].1 -= ny * push;
                }
                (false, false) => {
                    let half = push * 0.5;
                    deltas[i].0 -= nx * half;
                    deltas[i].1 -= ny * half;
                    deltas[j].0 += nx * half;
                    deltas[j].1 += ny * half;
                }
            }
        }
    }
}

/// Подбирает величину выталкивания `push` для режима `Soft` / `Hard` с учётом плавного шага баз и кристаллов.
fn compute_push(
    mode: CollisionMode,
    a: &Collider,
    b: &Collider,
    overlap: f32,
    dt_sec: f32,
    balance: &BalanceConfig,
) -> f32 {
    match mode {
        CollisionMode::Soft => {
            if a.kind == ColliderKind::BaseDisk && b.kind == ColliderKind::BaseDisk {
                overlap.min(balance.world.zone_repulsion_strength * dt_sec * 2.0)
            } else {
                overlap * (SEPARATION_PUSH_PER_SEC * dt_sec).min(0.5)
            }
        }
        CollisionMode::Hard => {
            if a.kind == ColliderKind::Crystal || b.kind == ColliderKind::Crystal {
                overlap.min(CRYSTAL_PUSH_SPEED_PX_PER_SEC * dt_sec)
            } else {
                overlap
            }
        }
    }
}
