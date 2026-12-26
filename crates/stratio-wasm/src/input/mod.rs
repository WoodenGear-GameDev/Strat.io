//! Модуль ввода браузерного клиента (`stratio-wasm`).
//! Опирается на docs/client_and_controls.md §3 и §5 (`PointerEvent`, жесты, дабл-тап, горячие клавиши).

pub mod controls;
pub mod gesture;

pub use controls::{ControlsState, KeyAction, KeyDownResult};
pub use gesture::{GestureTracker, MoveOutcome, TapEvent, edge_zoom_side_at};
