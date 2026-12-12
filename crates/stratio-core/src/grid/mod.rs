//! Гексагональная сетка базы Stratio (docs/architecture.md §6).
//! Содержит аксиальную математику `(q, r)` для pointy-top гексов.

pub mod axial;

pub use axial::{AxialCoord, axial_to_pixel, pixel_to_axial};
