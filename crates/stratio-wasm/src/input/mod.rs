//! Модуль ввода браузерного клиента (`stratio-wasm`).
//! Опирается на docs/client_and_controls.md §3 (единый `PointerEvent`, мультитач и хоткеи ПК).

pub mod hotkeys;
pub mod pointer;

pub use hotkeys::HotkeyState;
pub use pointer::PointerTracker;
