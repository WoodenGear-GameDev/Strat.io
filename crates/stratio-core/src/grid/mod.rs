//! Гексагональная сетка базы Stratio (docs/architecture.md §6).
//! Содержит аксиальную математику `(q, r)`, 3 фиксированных ромба `Rhombus(0..=2)` и окружность Вельцля.

pub mod axial;
pub mod rhombus;
pub mod welzl;

pub use axial::{AxialCoord, axial_to_pixel, core_hex_radius, insert_hex_disk, pixel_to_axial};
pub use rhombus::{ALL_RHOMBUSES, Rhombus, nearest_rhombus, unit_hex_vertex, unit_rhombus_vertices};
pub use welzl::{Circle, open_hexes_enclosing_circle};
