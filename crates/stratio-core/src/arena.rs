//! Чистая геометрия 3-кольцевой арены и мировых координат слотов (`docs/architecture.md` §4, §6).
//! Не зависит от `world`, `movement`, `drone` и `combat` — служит единым источником формул
//! для ядра, сервера, ИИ, `stratio-sim` и `stratio-wasm`.

use std::f32::consts::PI;

use crate::config::BalanceConfig;
use crate::grid;
use crate::types::SlotId;

/// √3 с точностью `f32` — шаг между центрами соседних pointy-top гексов равен `√3 * hex_size`.
const SQRT_3: f32 = 1.732_050_8;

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

/// Индекс кольца (`0`, `1` или `2`) для массивов конфига и телеметрии `CoreEvent`.
pub fn ring_index_at(x: f32, y: f32, balance: &BalanceConfig) -> u8 {
    ring_of_point(x, y, balance) - 1
}

/// Физический радиус диска зоны Ядра (`95` для Lv1, `145` для Lv2+).
pub fn zone_radius(hq_level: u8, balance: &BalanceConfig) -> f32 {
    if hq_level >= 2 {
        balance.world.zone_lv2_radius
    } else {
        balance.world.zone_base_radius
    }
}

/// Физический радиус диска открытых гексов вокруг Узла (`√3 * node_hex_radius * hex_size + hex_size`).
/// При `node_hex_radius = 1` и `hex_size = 34` даёт `~92.9` px — точно покрывает 7 открытых гексов Узла
/// (ранее `(node_hex_radius + 0.5) * hex_size = 51` px допускало перекрытие гексов соседних Узлов).
pub fn node_disk_radius(balance: &BalanceConfig) -> f32 {
    let r = balance.buildings.node_hex_radius.max(0) as f32;
    (SQRT_3 * r + 1.0) * balance.world.hex_size
}

/// Минимальный радиус целевого кольца базы по уровню Ядра (без запаса `ring_margin`).
pub fn min_ring_border(hq_level: u8, balance: &BalanceConfig) -> f32 {
    match hq_level {
        1 => 0.0,
        2 => balance.world.ring1_radius,
        _ => balance.world.ring2_radius,
    }
}

/// Равновесный радиус `r_eq` кольца (`1025 / 2675 / 3900` при стандартном конфиге).
pub fn equilibrium_radius(hq_level: u8, balance: &BalanceConfig) -> f32 {
    let w = &balance.world;
    match hq_level {
        1 => w.ring1_radius * 0.5,
        2 => (w.ring1_radius + w.ring2_radius) * 0.5,
        _ => (w.ring2_radius + w.map_radius) * 0.5,
    }
}

/// Мировые координаты центра слота `slot` относительно центра базы `(base_x, base_y)`.
pub fn slot_world_pos(base_x: f32, base_y: f32, slot: SlotId, hex_size: f32) -> (f32, f32) {
    let (cx, cy) = grid::axial_to_pixel(slot.coord(), hex_size);
    (base_x + cx, base_y + cy)
}

/// Строит плоский список точек `[x0, y0, ...]` полярной дуги от `from` к `to` для маршрута.
pub fn sample_polar_arc(
    from_x: f32,
    from_y: f32,
    to_x: f32,
    to_y: f32,
    segments: usize,
) -> Vec<f32> {
    let steps = segments.max(1);
    let mut out = Vec::with_capacity((steps + 1) * 2);
    for i in 0..=steps {
        let t = (i as f32) / (steps as f32);
        let (px, py) = polar_lerp(from_x, from_y, to_x, to_y, t);
        out.push(px);
        out.push(py);
    }
    out
}

/// Единичный вектор направления следующего шага по полярной дуге из `from` к `to`.
pub fn polar_step_direction(from_x: f32, from_y: f32, to_x: f32, to_y: f32) -> (f32, f32) {
    let (nx, ny) = polar_lerp(from_x, from_y, to_x, to_y, 0.15);
    let dx = nx - from_x;
    let dy = ny - from_y;
    let len = dx.hypot(dy);
    if len < 1e-4 {
        (0.0, 0.0)
    } else {
        (dx / len, dy / len)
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
pub(crate) fn clamp_to_radius(x: f32, y: f32, max_r: f32) -> (f32, f32) {
    let r = x.hypot(y);
    if r > max_r && r > 1e-4 {
        let scale = max_r / r;
        (x * scale, y * scale)
    } else {
        (x, y)
    }
}

fn polar_lerp(from_x: f32, from_y: f32, to_x: f32, to_y: f32, t: f32) -> (f32, f32) {
    let r1 = from_x.hypot(from_y);
    let r2 = to_x.hypot(to_y);
    let theta1 = from_y.atan2(from_x);
    let dtheta = shortest_angle_diff(theta1, to_y.atan2(to_x));

    if r1 < 1.0 || r2 < 1.0 || dtheta.abs() < 0.05 {
        return (from_x + (to_x - from_x) * t, from_y + (to_y - from_y) * t);
    }
    let r = r1 + (r2 - r1) * t;
    let (sin_t, cos_t) = (theta1 + dtheta * t).sin_cos();
    (r * cos_t, r * sin_t)
}
