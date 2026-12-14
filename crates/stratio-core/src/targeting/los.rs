//! Простая проверка линии огня (`LoS`) для `hitscan`-выстрелов (`docs/architecture.md` §8).

use crate::arena;
use crate::config::BalanceConfig;
use crate::types::SlotId;
use crate::world::PlayerBase;

/// Проверяет, пересекает ли отрезок `(ax, ay) -> (bx, by)` круг с центром `(cx, cy)` и радиусом `r`.
pub(super) fn segment_hits_circle(
    ax: f32,
    ay: f32,
    bx: f32,
    by: f32,
    cx: f32,
    cy: f32,
    r: f32,
) -> bool {
    let abx = bx - ax;
    let aby = by - ay;
    let len_sq = abx * abx + aby * aby;
    if len_sq < 1e-6 {
        return (cx - ax).hypot(cy - ay) <= r;
    }
    let t = (((cx - ax) * abx + (cy - ay) * aby) / len_sq).clamp(0.0, 1.0);
    let px = ax + abx * t;
    let py = ay + aby * t;
    let dx = cx - px;
    let dy = cy - py;
    dx * dx + dy * dy <= r * r
}

/// Ищет ближайшее к точке стрельбы `(from_x, from_y)` живое здание базы `target_base`,
/// которое пересекает луч к `target_slot` (включая само `target_slot`).
pub(super) fn first_hit_building_on_ray(
    from_x: f32,
    from_y: f32,
    target_base: &PlayerBase,
    target_slot: SlotId,
    balance: &BalanceConfig,
) -> Option<SlotId> {
    let hex_size = balance.world.hex_size;
    let target_b = target_base.grid.buildings().get(&target_slot)?;
    if target_b.hp <= 0.0 {
        return None;
    }

    let (tx, ty) = arena::slot_world_pos(target_base.x, target_base.y, target_slot, hex_size);
    let welzl = target_base.grid.welzl();
    if !segment_hits_circle(
        from_x,
        from_y,
        tx,
        ty,
        target_base.x + welzl.x,
        target_base.y + welzl.y,
        welzl.radius,
    ) {
        return Some(target_slot);
    }

    let mut best_slot = target_slot;
    let mut best_dist_sq = (tx - from_x).powi(2) + (ty - from_y).powi(2);

    for (&slot, b) in target_base.grid.buildings() {
        if b.hp <= 0.0 || slot == target_slot {
            continue;
        }
        let (bx, by) = arena::slot_world_pos(target_base.x, target_base.y, slot, hex_size);
        let radius = balance.buildings.spec(b.kind).radius * 0.85;
        if segment_hits_circle(from_x, from_y, tx, ty, bx, by, radius) {
            let d_sq = (bx - from_x).powi(2) + (by - from_y).powi(2);
            if d_sq < best_dist_sq {
                best_dist_sq = d_sq;
                best_slot = slot;
            }
        }
    }

    Some(best_slot)
}
