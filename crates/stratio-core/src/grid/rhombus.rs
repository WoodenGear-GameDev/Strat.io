//! Геометрия 3 фиксированных секторов-ромбов `Rhombus(0..=2)` внутри pointy-top гекса.
//! Формулы перенесены 1-в-1 из прототипа (`stratio-vibe-prototype/client/src/game/hex.ts`)
//! и опираются на docs/architecture.md §6: в одном гексе допустимы либо один целый модуль `Full`,
//! либо до 3 Генераторов в строго фиксированных парах треугольников `(0,1)`, `(2,3)`, `(4,5)`.

use std::f32::consts::{FRAC_PI_3, FRAC_PI_6};

use super::axial::{self, AxialCoord};

/// Все 3 фиксированных ромба гекса в порядке обхода.
pub const ALL_RHOMBUSES: [Rhombus; 3] = [Rhombus::Sector0, Rhombus::Sector1, Rhombus::Sector2];

/// Номер фиксированного ромба внутри одного гекса (`0..=2`).
///
/// Явные числовые значения (`= 0`, `= 1`, `= 2`) позволяют безопасно переводить
/// вариант в байт `rhombus as u8` на границе WASM и при этом запрещают
/// существование «четвёртого» ромба на уровне системы типов Rust.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Rhombus {
    /// Пара треугольников `(0, 1)` — вершины `[центр, v0, v1, v2]`.
    Sector0 = 0,
    /// Пара треугольников `(2, 3)` — вершины `[центр, v2, v3, v4]`.
    Sector1 = 1,
    /// Пара треугольников `(4, 5)` — вершины `[центр, v4, v5, v0]`.
    Sector2 = 2,
}

impl Rhombus {
    /// Преобразует числовой индекс `0`, `1` или `2` в `Rhombus` (или `None` для неверного числа).
    pub fn from_index(index: u8) -> Option<Self> {
        match index {
            0 => Some(Self::Sector0),
            1 => Some(Self::Sector1),
            2 => Some(Self::Sector2),
            _ => None,
        }
    }
}

/// Вычисляет координаты одной из 6 вершин правильного pointy-top гекса единичного радиуса (`1.0`).
///
/// Вершины идут по кругу с шагом `60°` (`FRAC_PI_3`) и сдвигом `-30°` (`-FRAC_PI_6`),
/// чтобы острые углы гекса смотрели строго вверх (`-Y`) и вниз (`+Y`).
/// Остаток `% 6` позволяет безопасно передавать `index = 6` (он замкнётся на вершину `0`).
pub fn unit_hex_vertex(vertex_index: usize) -> (f32, f32) {
    let i = (vertex_index % 6) as f32;
    let angle = FRAC_PI_3 * i - FRAC_PI_6;
    (angle.cos(), angle.sin())
}

/// Возвращает 4 вершины выбранного ромба в единичном масштабе (`hex_size = 1.0`)
/// относительно центра гекса `(0.0, 0.0)` в плоском массиве `[x0, y0, x1, y1, x2, y2, x3, y3]`.
///
/// Порядок вершин: `[центр (0,0), v0, v1, v2]`, где `s = (rhombus as usize) * 2`:
/// - `Sector0` → `(0, 0), v0, v1, v2`;
/// - `Sector1` → `(0, 0), v2, v3, v4`;
/// - `Sector2` → `(0, 0), v4, v5, v0`.
pub fn unit_rhombus_vertices(rhombus: Rhombus) -> [f32; 8] {
    let s = (rhombus as usize) * 2;
    let (v0x, v0y) = unit_hex_vertex(s);
    let (v1x, v1y) = unit_hex_vertex(s + 1);
    let (v2x, v2y) = unit_hex_vertex(s + 2);

    [0.0, 0.0, v0x, v0y, v1x, v1y, v2x, v2y]
}

/// Определяет ближайший из 3 фиксированных ромбов внутри гекса `coord` к мировой точке `(world_x, world_y)`.
///
/// У ромба `[C, v0, v1, v2]` отрезок `C → v1` является главной диагональю, поэтому его геометрический
/// центр лежит строго посередине: `C + 0.5 * hex_size * v1`. Выбираем сектор с минимальным
/// расстоянием от `(world_x, world_y)` до этого центра (1-в-1 с `findLocalRhombusVerts` в прототипе).
pub fn nearest_rhombus(world_x: f32, world_y: f32, coord: AxialCoord, hex_size: f32) -> Rhombus {
    let (cx, cy) = axial::axial_to_pixel(coord, hex_size);
    let mut best = Rhombus::Sector0;
    let mut best_dist = f32::INFINITY;

    for rhombus in ALL_RHOMBUSES {
        let mid_vertex_index = (rhombus as usize) * 2 + 1;
        let (vx, vy) = unit_hex_vertex(mid_vertex_index);

        let center_x = cx + vx * hex_size * 0.5;
        let center_y = cy + vy * hex_size * 0.5;
        let dist = (center_x - world_x).hypot(center_y - world_y);

        if dist < best_dist {
            best_dist = dist;
            best = rhombus;
        }
    }

    best
}
