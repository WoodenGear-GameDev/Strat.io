//! Гексагональная сетка базы Stratio (docs/architecture.md §6).
//! Содержит аксиальную математику `(q, r)` и 3 фиксированных ромба `Rhombus(0..=2)`.

pub mod axial;
pub mod rhombus;

pub use axial::{AxialCoord, axial_to_pixel, pixel_to_axial};
pub use rhombus::{ALL_RHOMBUSES, Rhombus, nearest_rhombus, unit_hex_vertex, unit_rhombus_vertices};
