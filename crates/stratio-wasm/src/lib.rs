//! Толстый клиент Stratio в браузере (`.wasm`, `docs/client_and_controls.md`).
//! Минимальный каркас Шага 0.1 для проверки таргета `wasm32-unknown-unknown` и `wasm-pack`.

use stratio_core::config::BalanceConfig;
use wasm_bindgen::prelude::*;

/// Базовая проверка инициализации WASM-модуля и встроенного баланса.
#[wasm_bindgen]
pub fn stratio_wasm_ready() -> u32 {
    let _balance = BalanceConfig::embedded();
    1
}
