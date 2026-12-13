//! Модуль ввода браузерного клиента (`stratio-wasm`).
//! Опирается на docs/client_and_controls.md §3 и §5 (`PointerEvent`, свайп-кисть, мультитач и хоткеи ПК).

pub mod brush;
pub mod double_tap;
pub mod hotkeys;
pub mod pointer;

pub use brush::BrushState;
pub use double_tap::DoubleTapDetector;
pub use hotkeys::{HotkeyAction, HotkeyState};
pub use pointer::PointerTracker;
