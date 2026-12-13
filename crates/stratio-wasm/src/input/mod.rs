//! Модуль ввода браузерного клиента (`stratio-wasm`).
//! Опирается на docs/client_and_controls.md §3 (единый `PointerEvent` и 2-пальцевый мультитач).

pub mod pointer;

pub use pointer::PointerTracker;
