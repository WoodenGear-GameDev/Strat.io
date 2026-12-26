//! Чистая геометрия 3-кольцевой арены и мировых координат слотов (`docs/architecture.md` §4, §6).
//! Не зависит от `world`, `movement`, `drone` и `combat` — служит единым источником формул
//! для ядра, сервера, ИИ, `stratio-sim` и `stratio-wasm`.

use std::f32::consts::{PI, TAU};

use crate::config::BalanceConfig;
use crate::grid;
use stratio_types::SlotId;

/// √3 с точностью `f32` — шаг между центрами соседних pointy-top гексов равен `√3 * hex_size`.
const SQRT_3: f32 = 1.732_050_8;
/// Радиус открываемых гексов вокруг живого Узла (`1` гекс → 7-гексовый диск).
pub const NODE_HEX_RADIUS: i32 = 1;

/// Радиус открытой зоны вокруг Ядра в гексах: `1` на Lv1 (7 гексов), `2` на Lv2+ (19 гексов).
pub fn core_hex_radius(hq_level: u8) -> i32 {
    if hq_level <= 1 { 1 } else { 2 }
}

/// Номер кольца арены (`1`, `2` или `3`) для мировой точки `(x, y)`.
pub fn ring_of_point(x: f32, y: f32, balance: &BalanceConfig) -> u8 {
    let r = x.hypot(y);
    if r <= balance.world.ring1_radius {
        1
    } else if r <= balance.world.ring2_radius {
        2
    } else {
        3
    }
}

/// Разница уровней перегрева дрона (`tier_diff > 0`) при нахождении во внутреннем кольце.
/// Дроны в доке под щитом апа Ядра имеют иммунитет (`0`).
pub fn drone_ring_tier_diff(
    drone_x: f32,
    drone_y: f32,
    owner_hq_level: u8,
    has_upgrade_shield: bool,
    in_dock: bool,
    balance: &BalanceConfig,
) -> u8 {
    if has_upgrade_shield && in_dock {
        0
    } else {
        owner_hq_level.saturating_sub(ring_of_point(drone_x, drone_y, balance))
    }
}

/// Индекс кольца (`0`, `1` или `2`) для массивов конфига и телеметрии `CoreEvent`.
pub fn ring_index_at(x: f32, y: f32, balance: &BalanceConfig) -> u8 {
    ring_of_point(x, y, balance) - 1
}

/// Апофема правильного гекса `(√3 / 2) * hex_size` (половина расстояния между центрами соседних гексов).
pub fn hex_apothem(hex_size: f32) -> f32 {
    (SQRT_3 * 0.5) * hex_size
}

/// Физический радиус диска открытых гексов вокруг центра с `rings` кольцами гексов:
/// `(√3 * rings + 1.0) * hex_size` (`92.89` px при `rings = 1`, `151.78` px при `rings = 2`).
pub fn hex_disk_radius(rings: i32, hex_size: f32) -> f32 {
    (SQRT_3 * (rings.max(0) as f32) + 1.0) * hex_size
}

/// Физический радиус диска зоны Ядра (`92.89` px для Lv1, `151.78` px для Lv2+).
pub fn zone_radius(hq_level: u8, balance: &BalanceConfig) -> f32 {
    hex_disk_radius(core_hex_radius(hq_level), balance.world.hex_size)
}

/// Физический радиус диска открытых гексов вокруг Узла (`92.89` px при `NODE_HEX_RADIUS = 1`).
pub fn node_disk_radius(balance: &BalanceConfig) -> f32 {
    hex_disk_radius(NODE_HEX_RADIUS, balance.world.hex_size)
}

/// Радиус докинга базы `R_dock = welzl_r + dock_extra_hexes * hex_size`.
pub fn dock_radius(welzl_r: f32, balance: &BalanceConfig) -> f32 {
    welzl_r + balance.drones.dock_extra_hexes * balance.world.hex_size
}

/// Минимальный радиус целевого кольца базы по уровню Ядра.
pub fn min_ring_border(hq_level: u8, balance: &BalanceConfig) -> f32 {
    match hq_level {
        1 => 0.0,
        2 => balance.world.ring1_radius,
        _ => balance.world.ring2_radius,
    }
}

/// Запретный внутренний радиус обхода колец для дронов владельца с уровнем Ядра `hq_level`.
pub fn drone_ring_avoid_radius(hq_level: u8, balance: &BalanceConfig) -> f32 {
    let border = min_ring_border(hq_level, balance);
    if border > 0.0 {
        border + 18.0
    } else {
        0.0
    }
}

/// Равновесный радиус `r_eq` кольца (`1300 / 3200 / 4400` при стандартном конфиге).
pub fn equilibrium_radius(hq_level: u8, balance: &BalanceConfig) -> f32 {
    let w = &balance.world;
    match hq_level {
        1 => w.ring1_radius * 0.5,
        2 => (w.ring1_radius + w.ring2_radius) * 0.5,
        _ => (w.ring2_radius + w.map_radius) * 0.5,
    }
}

/// Мировые координаты центра слота `slot` относительно центра базы `(base_x, base_y)`.
/// Для `SlotId::Rhombus` возвращает центроид ромба (середину диагонали к внешней вершине).
pub fn slot_world_pos(base_x: f32, base_y: f32, slot: SlotId, hex_size: f32) -> (f32, f32) {
    let (cx, cy) = grid::axial_to_pixel(slot.coord(), hex_size);
    match slot {
        SlotId::Full(_) => (base_x + cx, base_y + cy),
        SlotId::Rhombus(_, sector) => {
            let (vx, vy) = grid::unit_hex_vertex((sector as usize) * 2 + 1);
            (base_x + cx + vx * hex_size * 0.5, base_y + cy + vy * hex_size * 0.5)
        }
    }
}

/// Параметры обхода «касательная → дуга → касательная» вокруг запретного круга `(0, 0)`.
struct RingDetour {
    t1_x: f32,
    t1_y: f32,
    t2_x: f32,
    t2_y: f32,
    theta_1: f32,
    sign: f32,
    arc_span: f32,
}

/// Возвращает `Some(RingDetour)`, если отрезок `A -> B` пересекает запретный круг `forbidden_r`
/// (и ни старт, ни финиш не лежат уже внутри него).
fn compute_ring_detour(
    from_x: f32,
    from_y: f32,
    to_x: f32,
    to_y: f32,
    forbidden_r: f32,
) -> Option<RingDetour> {
    const BOUNDARY_TOL: f32 = 24.0;
    if forbidden_r <= 0.0 {
        return None;
    }
    let r_a = from_x.hypot(from_y);
    let r_b = to_x.hypot(to_y);
    if r_a < forbidden_r - BOUNDARY_TOL || r_b < forbidden_r - BOUNDARY_TOL {
        return None;
    }
    let dx = to_x - from_x;
    let dy = to_y - from_y;
    let len_sq = dx * dx + dy * dy;
    if len_sq < 1e-6 {
        return None;
    }
    let t_closest = (-(from_x * dx + from_y * dy) / len_sq).clamp(0.0, 1.0);
    let cx = from_x + dx * t_closest;
    let cy = from_y + dy * t_closest;
    let hit_r = (forbidden_r - 0.5).max(0.0);
    if cx * cx + cy * cy >= hit_r * hit_r {
        return None;
    }

    let ang_a = from_y.atan2(from_x);
    let ang_b = to_y.atan2(to_x);
    let delta = shortest_angle_diff(ang_a, ang_b);
    let sign = if delta >= 0.0 { 1.0_f32 } else { -1.0_f32 };
    let eff_r_a = r_a.max(forbidden_r);
    let eff_r_b = r_b.max(forbidden_r);
    let alpha_a = (forbidden_r / eff_r_a).clamp(-1.0, 1.0).acos();
    let alpha_b = (forbidden_r / eff_r_b).clamp(-1.0, 1.0).acos();
    let arc_span = (delta.abs() - alpha_a - alpha_b).max(0.0);
    if arc_span <= 1e-4 {
        return None;
    }
    let theta_1 = ang_a + sign * alpha_a;
    let theta_2 = theta_1 + sign * arc_span;
    Some(RingDetour {
        t1_x: forbidden_r * theta_1.cos(),
        t1_y: forbidden_r * theta_1.sin(),
        t2_x: forbidden_r * theta_2.cos(),
        t2_y: forbidden_r * theta_2.sin(),
        theta_1,
        sign,
        arc_span,
    })
}

/// Строит плоский список точек `[x0, y0, ...]` маршрута от `from` к `to`:
/// прямая, если путь не задевает запретный круг `forbidden_r`, иначе равномерная по длине
/// траектория «касательная → дуга → касательная».
pub fn sample_ring_avoid_path(
    from_x: f32,
    from_y: f32,
    to_x: f32,
    to_y: f32,
    forbidden_r: f32,
    segments: usize,
) -> Vec<f32> {
    let steps = segments.max(1);
    let mut out = Vec::with_capacity((steps + 1) * 2);
    let Some(detour) = compute_ring_detour(from_x, from_y, to_x, to_y, forbidden_r) else {
        for i in 0..=steps {
            let t = (i as f32) / (steps as f32);
            out.push(from_x + (to_x - from_x) * t);
            out.push(from_y + (to_y - from_y) * t);
        }
        return out;
    };

    let l1 = (detour.t1_x - from_x).hypot(detour.t1_y - from_y);
    let l2 = forbidden_r * detour.arc_span;
    let l3 = (to_x - detour.t2_x).hypot(to_y - detour.t2_y);
    let total = (l1 + l2 + l3).max(1e-4);

    for i in 0..=steps {
        let s = total * (i as f32) / (steps as f32);
        let (px, py) = if s <= l1 {
            let u = s / l1.max(1e-4);
            (
                from_x + (detour.t1_x - from_x) * u,
                from_y + (detour.t1_y - from_y) * u,
            )
        } else if s <= l1 + l2 {
            let theta = detour.theta_1 + detour.sign * ((s - l1) / forbidden_r.max(1e-4));
            (forbidden_r * theta.cos(), forbidden_r * theta.sin())
        } else {
            let u = (s - l1 - l2) / l3.max(1e-4);
            (
                detour.t2_x + (to_x - detour.t2_x) * u,
                detour.t2_y + (to_y - detour.t2_y) * u,
            )
        };
        out.push(px);
        out.push(py);
    }
    out
}

/// Единичный вектор направления следующего шага от `from` к `to`:
/// напрямую, если отрезок не пересекает запретный круг `forbidden_r`, иначе вдоль касательной/дуги.
pub fn ring_avoid_step_direction(
    from_x: f32,
    from_y: f32,
    to_x: f32,
    to_y: f32,
    forbidden_r: f32,
) -> (f32, f32) {
    let dx = to_x - from_x;
    let dy = to_y - from_y;
    let len_sq = dx * dx + dy * dy;
    if len_sq < 1e-6 {
        return (0.0, 0.0);
    }
    let len = len_sq.sqrt();
    let Some(detour) = compute_ring_detour(from_x, from_y, to_x, to_y, forbidden_r) else {
        return (dx / len, dy / len);
    };

    let d1 = (detour.t1_x - from_x).hypot(detour.t1_y - from_y);
    if d1 > 12.0 {
        return ((detour.t1_x - from_x) / d1, (detour.t1_y - from_y) / d1);
    }
    if detour.arc_span <= 0.04 {
        return (dx / len, dy / len);
    }
    let theta_next = detour.theta_1 + detour.sign * detour.arc_span.min(0.18);
    let nx = (forbidden_r + 1.0) * theta_next.cos();
    let ny = (forbidden_r + 1.0) * theta_next.sin();
    let vx = nx - from_x;
    let vy = ny - from_y;
    let vlen = vx.hypot(vy);
    if vlen < 1e-4 {
        (dx / len, dy / len)
    } else {
        (vx / vlen, vy / vlen)
    }
}

/// Кратчайшая знаковая разность углов в `[-π, π]`.
pub fn shortest_angle_diff(from: f32, to: f32) -> f32 {
    let mut diff = (to - from) % (2.0 * PI);
    if diff > PI {
        diff -= 2.0 * PI;
    } else if diff < -PI {
        diff += 2.0 * PI;
    }
    diff
}

/// Безопасная нормализация вектора `(dx, dy)` с длиной `dist`: при `dist <= 1e-3` возвращает `(1, 0)`.
pub(crate) fn safe_unit_dir(dx: f32, dy: f32, dist: f32) -> (f32, f32) {
    if dist > 1e-3 {
        (dx / dist, dy / dist)
    } else {
        (1.0, 0.0)
    }
}

/// Ограничивает мировую точку `(x, y)` кругом радиуса `max_r` от центра арены.
pub fn clamp_to_radius(x: f32, y: f32, max_r: f32) -> (f32, f32) {
    let r = x.hypot(y);
    if r > max_r && r > 1e-4 {
        let scale = max_r / r;
        (x * scale, y * scale)
    } else {
        (x, y)
    }
}

/// Один шаг детерминированного ГПСЧ `SplitMix64`.
pub fn next_u64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Псевдослучайное число в полуинтервале `[0.0, 1.0)` из старших 24 бит `SplitMix64`.
pub fn next_unit_f32(state: &mut u64) -> f32 {
    ((next_u64(state) >> 40) as f32) / ((1u32 << 24) as f32)
}

/// Квадрат расстояния от `(x, y)` до ближайшей точки из `points` (`f32::MAX` для пустого среза).
pub(crate) fn nearest_dist_sq(x: f32, y: f32, points: &[(f32, f32)]) -> f32 {
    let mut best = f32::MAX;
    for &(px, py) in points {
        let d_sq = (x - px).powi(2) + (y - py).powi(2);
        if d_sq < best {
            best = d_sq;
        }
    }
    best
}

/// Равномерная случайная точка в кольце `[min_r, max_r]` (при `min_r = 0.0` — в круге).
pub(crate) fn sample_annulus_point(min_r: f32, max_r: f32, rng: &mut u64) -> (f32, f32) {
    let min_sq = min_r * min_r;
    let span_sq = (max_r * max_r - min_sq).max(0.0);
    let r = (min_sq + next_unit_f32(rng) * span_sq).sqrt();
    let angle = next_unit_f32(rng) * TAU;
    (r * angle.cos(), r * angle.sin())
}

/// Выбирает точку в кольце `[min_r, max_r]` из `k` кандидатов (Best-of-K) с максимальным удалением от `avoid`.
pub(crate) fn best_of_k_in_annulus(
    min_r: f32,
    max_r: f32,
    k: usize,
    avoid: &[(f32, f32)],
    min_avoid_dist_sq: f32,
    reject: impl Fn(f32, f32) -> bool,
    rng: &mut u64,
) -> Option<(f32, f32)> {
    let mut best: Option<((f32, f32), f32)> = None;
    for _ in 0..k {
        let (x, y) = sample_annulus_point(min_r, max_r, rng);
        if reject(x, y) {
            continue;
        }
        let d_sq = nearest_dist_sq(x, y, avoid);
        if d_sq < min_avoid_dist_sq {
            continue;
        }
        if best.is_none_or(|(_, best_sq)| d_sq > best_sq) {
            best = Some(((x, y), d_sq));
        }
    }
    best.map(|(pos, _)| pos)
}

/// Проверяет пересечение кругов `(ax, ay)` и `(bx, by)` ближе `min_dist`.
/// Возвращает `Some((nx, ny, overlap))` с единичной нормалью `b -> a`.
pub(crate) fn circle_overlap(
    ax: f32,
    ay: f32,
    bx: f32,
    by: f32,
    min_dist: f32,
) -> Option<(f32, f32, f32)> {
    let dx = ax - bx;
    let dy = ay - by;
    let dist_sq = dx * dx + dy * dy;
    if dist_sq >= min_dist * min_dist {
        return None;
    }
    let dist = dist_sq.sqrt();
    let (nx, ny) = safe_unit_dir(dx, dy, dist);
    Some((nx, ny, min_dist - dist))
}
