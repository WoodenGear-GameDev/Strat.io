//! Браузерный WASM-мост Stratio (`stratio-wasm`).
//! Опирается на docs/client_and_controls.md §1 (типизированный мост через wasm-bindgen)
//! и docs/roadmap.md (Этап A.1 — минимальная связка WASM <-> TS).

use wasm_bindgen::prelude::wasm_bindgen;

/// Подтверждает, что WASM-модуль загрузился и отвечает из Rust в TypeScript.
#[wasm_bindgen]
pub fn engine_ready() -> String {
    String::from("stratio-wasm ready")
}
