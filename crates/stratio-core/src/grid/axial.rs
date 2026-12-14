//! Аксиальная система координат `(q, r)` для pointy-top гексов (острая вершина вверх).
//! Формулы перенесены 1-в-1 из прототипа (`stratio-vibe-prototype/client/src/game/hex.ts`)
//! и опираются на docs/architecture.md §6: Ядро всегда стоит в `(0, 0)`, база не вращается.

use std::collections::BTreeSet;

/// √3 с полной точностью `f32` — ширина pointy-top гекса равна `√3 * hex_size`.
const SQRT_3: f32 = 1.732_050_8;

/// Дискретные аксиальные координаты одного гекса на сетке базы (Ядро всегда в `(0, 0)`).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AxialCoord {
    /// Горизонтальная ось сетки (вправо: `+1`, влево: `-1`).
    pub q: i32,
    /// Диагональная ось сетки (вправо-вниз: `+1`, влево-вверх: `-1`).
    pub r: i32,
}

/// Радиус открытой зоны вокруг Ядра в гексах: `1` на Lv1 (7 гексов), `2` на Lv2+ (19 гексов).
pub fn core_hex_radius(hq_level: u8) -> i32 {
    if hq_level <= 1 { 1 } else { 2 }
}

/// Добавляет в `out` все гексы на расстоянии не больше `radius` шагов от `center`.
pub fn insert_hex_disk(center: AxialCoord, radius: i32, out: &mut BTreeSet<AxialCoord>) {
    for q in (center.q - radius)..=(center.q + radius) {
        for r in (center.r - radius)..=(center.r + radius) {
            let hex = AxialCoord { q, r };
            if hex_distance(center, hex) <= radius {
                out.insert(hex);
            }
        }
    }
}

/// Переводит мировую точку `(x, y)` относительно центра базы `(0, 0)` в ближайший целый гекс `(q, r)`.
pub fn pixel_to_axial(x: f32, y: f32, hex_size: f32) -> AxialCoord {
    // Обратная матрица к `axial_to_pixel` для pointy-top гексов:
    //   qf = ((√3 / 3) * x - (1 / 3) * y) / hex_size
    //   rf = ((2 / 3) * y) / hex_size
    let qf = ((SQRT_3 / 3.0) * x - (1.0 / 3.0) * y) / hex_size;
    let rf = ((2.0 / 3.0) * y) / hex_size;
    // Третья скрытая кубическая ось (инвариант `q + r + s = 0`).
    let sf = -qf - rf;

    cube_round(qf, rf, sf)
}

/// Переводит целые аксиальные координаты гекса `(q, r)` в мировые пиксели `(x, y)` его центра.
pub fn axial_to_pixel(coord: AxialCoord, hex_size: f32) -> (f32, f32) {
    let q = coord.q as f32;
    let r = coord.r as f32;

    // Шаг по `q` двигает строго вправо на `√3 * hex_size`;
    // шаг по `r` двигает вправо-вниз на `√3/2 * hex_size` по X и `1.5 * hex_size` по Y.
    let x = hex_size * (SQRT_3 * q + (SQRT_3 / 2.0) * r);
    let y = hex_size * 1.5 * r;

    (x, y)
}

/// Расстояние между двумя гексами в шагах по сетке (максимум по трём кубическим осям `q, r, s`).
fn hex_distance(a: AxialCoord, b: AxialCoord) -> i32 {
    let dq = (a.q - b.q).abs();
    let dr = (a.r - b.r).abs();
    let ds = ((a.q + a.r) - (b.q + b.r)).abs();
    dq.max(dr).max(ds)
}

/// Округляет дробные кубические координаты `(qf, rf, sf)` до ближайшего целого гекса (`q + r + s == 0`).
/// Находим ось с наибольшей ошибкой округления и пересчитываем её через две более точные.
fn cube_round(qf: f32, rf: f32, sf: f32) -> AxialCoord {
    let mut rq = qf.round();
    let mut rr = rf.round();
    let rs = sf.round();

    let dq = (rq - qf).abs();
    let dr = (rr - rf).abs();
    let ds = (rs - sf).abs();

    if dq > dr && dq > ds {
        rq = -rr - rs;
    } else if dr > ds {
        rr = -rq - rs;
    }

    AxialCoord {
        q: rq as i32,
        r: rr as i32,
    }
}
