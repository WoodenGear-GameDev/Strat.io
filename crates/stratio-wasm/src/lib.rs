//! Браузерный WASM-мост Stratio (`stratio-wasm`).
//! Опирается на docs/client_and_controls.md §1 (типизированный мост через wasm-bindgen)
//! и docs/roadmap.md (Этап A.1 — минимальная связка WASM <-> TS).

use std::f32::consts::{FRAC_PI_3, FRAC_PI_6};
use stratio_core::BalanceConfig;
use wasm_bindgen::prelude::wasm_bindgen;

/// Возвращает базовую геометрию арены из `balance/world.toml` одним типизированным объектом.
///
/// Читает значения через `BalanceConfig::embedded()` из общего ядра `stratio-core`,
/// чтобы клиент и будущий сервер всегда использовали идентичные числа.
#[wasm_bindgen]
pub fn arena_config() -> ArenaConfig {
    let world = BalanceConfig::embedded().world;
    ArenaConfig {
        hex_size: world.hex_size,
        ring1_radius: world.ring1_radius,
        ring2_radius: world.ring2_radius,
        map_radius: world.map_radius,
    }
}

/// Возвращает координаты 6 вершин правильного pointy-top гекса (острой вершиной вверх)
/// с центром в `(0, 0)` и радиусом `1.0`.
///
/// Формат возврата: плоский массив из 12 чисел `[x0, y0, x1, y1, ..., x5, y5]`,
/// где каждые два соседних числа — это 2D-координаты `(x, y)` одной вершины.
/// Именно такой плоский формат принимает `PIXI.Graphics.poly(...)`.
/// На границе WASM атрибут `#[wasm_bindgen]` сам превращает `Vec<f32>` в `Float32Array`.
#[wasm_bindgen]
pub fn unit_hex_vertices() -> Vec<f32> {
    // `mut` разрешает изменять массив (`push`); `with_capacity(12)` сразу выделяет
    // память под 6 вершин × 2 координаты, чтобы массив не расширялся в цикле.
    let mut vertices = Vec::with_capacity(12);

    // Все 6 вершин правильного гекса лежат на окружности радиуса 1 с шагом 60° (FRAC_PI_3 = π/3).
    // Сдвиг `-30°` (`-FRAC_PI_6 = -π/6`) поворачивает гекс так, чтобы острые вершины
    // смотрели строго вниз (+90°, y = +1) и вверх (+270°, y = -1; в браузере ось Y вниз).
    for i in 0..6 {
        // Счётчик цикла `i` всегда целый (`i32`), а константы углов — дробные (`f32`).
        // Rust запрещает молча смешивать типы, поэтому явно переводим `i` в `f32`.
        let angle = FRAC_PI_3 * (i as f32) - FRAC_PI_6;

        // Для точки на единичной окружности под углом `angle` её координаты всегда (cos, sin).
        vertices.push(angle.cos());
        vertices.push(angle.sin());
    }

    // В Rust последняя строка без `;` означает возврат значения из функции (аналог `return vertices;`).
    vertices
}

/// Типизированная структура параметров арены, передаваемая из Rust в TypeScript.
///
/// Атрибут `#[wasm_bindgen]` над структурой генерирует в JS/TS класс `ArenaConfig`
/// с готовыми геттерами для каждого `pub`-поля (`arena.hex_size`, `arena.ring1_radius` и т. д.)
/// и методом `.free()` для освобождения памяти WASM после чтения.
#[wasm_bindgen]
pub struct ArenaConfig {
    /// Радиус описанной окружности одного гекса в мировых пикселях.
    pub hex_size: f32,
    /// Радиус Кольца 1 от центра арены `(0, 0)`.
    pub ring1_radius: f32,
    /// Радиус Кольца 2 от центра арены `(0, 0)`.
    pub ring2_radius: f32,
    /// Внешний радиус Кольца 3 и всей арены.
    pub map_radius: f32,
}
