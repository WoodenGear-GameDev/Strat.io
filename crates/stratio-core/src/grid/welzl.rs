//! Минимальная описанная окружность (алгоритм Вельцля) по центрам открытых гексов `open_hexes`.
//! Опирается на docs/architecture.md §6: используется для `R_dock`, орбиты патруля дронов и broad-phase проверок.

use std::collections::BTreeSet;

use stratio_types::AxialCoord;

use super::axial;

use serde::{Deserialize, Serialize};

/// Допуск `f32` при проверке попадания точки внутрь окружности.
const CIRCLE_EPS: f32 = 1e-3;
/// Порог коллинеарности 3 точек (защита от деления на ноль).
const COLLINEAR_EPS: f32 = 1e-4;

/// Окружность в локальных мировых координатах базы (относительно Ядра `(0, 0)`).
#[derive(Clone, Copy, Serialize, Deserialize)]
pub struct Circle {
    pub x: f32,
    pub y: f32,
    pub radius: f32,
}

/// 2D-точка (вершина гекса) в локальных координатах базы.
#[derive(Clone, Copy)]
struct Point {
    x: f32,
    y: f32,
}

/// Находит минимальную окружность, охватывающую все открытые гексы `open_hexes`.
///
/// Сначала строит минимальную окружность по центрам гексов, затем прибавляет `hex_size` к радиусу —
/// так окружность гарантированно накрывает целиком каждый гекс (с запасом ~3% вместо перебора всех 6 углов).
pub fn open_hexes_enclosing_circle(open_hexes: &BTreeSet<AxialCoord>, hex_size: f32) -> Circle {
    if open_hexes.is_empty() {
        return Circle {
            x: 0.0,
            y: 0.0,
            radius: 0.0,
        };
    }

    let mut centers = Vec::with_capacity(open_hexes.len());
    for &hex in open_hexes {
        let (x, y) = axial::axial_to_pixel(hex, hex_size);
        centers.push(Point { x, y });
    }

    let mut circle = min_enclosing_circle(&centers);
    circle.radius += hex_size;
    circle
}

/// Итеративный алгоритм Вельцля: добавляет точки по одной и перестраивает окружность,
/// только когда очередная точка не помещается (фиксируя на границе 1, 2 или 3 точки).
fn min_enclosing_circle(points: &[Point]) -> Circle {
    if points.is_empty() {
        return Circle {
            x: 0.0,
            y: 0.0,
            radius: 0.0,
        };
    }

    // Старт: вырожденная окружность радиуса `0` в первой точке.
    let mut circle = Circle {
        x: points[0].x,
        y: points[0].y,
        radius: 0.0,
    };

    for i in 1..points.len() {
        let point_i = points[i];
        if contains_point(circle, point_i) {
            continue;
        }

        // Уровень 1: `point_i` снаружи — фиксируем её на границе и перепроверяем `0..i`.
        circle = Circle {
            x: point_i.x,
            y: point_i.y,
            radius: 0.0,
        };

        for j in 0..i {
            let point_j = points[j];
            if contains_point(circle, point_j) {
                continue;
            }

            // Уровень 2: `point_i` и `point_j` на границе — строим окружность по диаметру и проверяем `0..j`.
            circle = circle_from_2(point_i, point_j);

            for k in 0..j {
                let point_k = points[k];
                if contains_point(circle, point_k) {
                    continue;
                }

                // Уровень 3: все три точки на границе — описанная окружность треугольника.
                if let Some(circle_3) = circle_from_3(point_i, point_j, point_k) {
                    circle = circle_3;
                } else {
                    // Запасной случай для 3 точек на одной прямой: берём больший из диаметров.
                    let diam_ik = circle_from_2(point_i, point_k);
                    let diam_jk = circle_from_2(point_j, point_k);
                    circle = if diam_ik.radius >= diam_jk.radius {
                        diam_ik
                    } else {
                        diam_jk
                    };
                }
            }
        }
    }

    circle
}

/// Проверяет, лежит ли `point` внутри `circle` (с допуском `CIRCLE_EPS`).
fn contains_point(circle: Circle, point: Point) -> bool {
    let dist = (point.x - circle.x).hypot(point.y - circle.y);
    dist <= circle.radius + CIRCLE_EPS
}

/// Окружность по двум точкам, лежащим на её диаметре.
fn circle_from_2(point_a: Point, point_b: Point) -> Circle {
    let center_x = (point_a.x + point_b.x) * 0.5;
    let center_y = (point_a.y + point_b.y) * 0.5;
    let radius = (point_a.x - center_x).hypot(point_a.y - center_y);

    Circle {
        x: center_x,
        y: center_y,
        radius,
    }
}

/// Описанная окружность треугольника `(point_a, point_b, point_c)`, либо `None`, если точки на одной прямой.
fn circle_from_3(point_a: Point, point_b: Point, point_c: Point) -> Option<Circle> {
    // Определитель линейной системы 2×2 (= 4 × ориентированная площадь треугольника).
    let determinant = 2.0
        * (point_a.x * (point_b.y - point_c.y)
            + point_b.x * (point_c.y - point_a.y)
            + point_c.x * (point_a.y - point_b.y));

    if determinant.abs() < COLLINEAR_EPS {
        return None;
    }

    // Квадраты длин векторов вершин (появляются при раскрытии `(x - ax)² + (y - ay)² = R²`).
    let a_len_sq = point_a.x * point_a.x + point_a.y * point_a.y;
    let b_len_sq = point_b.x * point_b.x + point_b.y * point_b.y;
    let c_len_sq = point_c.x * point_c.x + point_c.y * point_c.y;

    // Центр равноудалённой точки по правилу Крамера.
    let center_x = (a_len_sq * (point_b.y - point_c.y)
        + b_len_sq * (point_c.y - point_a.y)
        + c_len_sq * (point_a.y - point_b.y))
        / determinant;
    let center_y = (a_len_sq * (point_c.x - point_b.x)
        + b_len_sq * (point_a.x - point_c.x)
        + c_len_sq * (point_b.x - point_a.x))
        / determinant;
    let radius = (point_a.x - center_x).hypot(point_a.y - center_y);

    Some(Circle {
        x: center_x,
        y: center_y,
        radius,
    })
}
