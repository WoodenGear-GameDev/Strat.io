//! Модуль ввода браузерного клиента (`stratio-wasm`).
//! Опирается на docs/client_and_controls.md §3 и §5 (`PointerEvent`, жесты, дабл-тап, WASD).

pub mod double_tap;
pub mod gesture;
pub mod hotkeys;

pub use double_tap::DoubleTapDetector;
pub use gesture::{GestureTracker, MoveOutcome};
pub use hotkeys::HeldMoveKeys;
