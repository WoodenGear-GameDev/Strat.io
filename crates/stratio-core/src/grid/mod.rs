//! Гексагональная сетка базы Stratio (`docs/architecture.md` §6).
//! Чистая аксиальная математика `(q, r)`, 3 фиксированных ромба `Rhombus(0..=2)` и окружность Вельцля.

mod axial;
mod rhombus;
mod welzl;

pub use axial::{AxialCoord, axial_to_pixel, hex_distance, insert_hex_disk, pixel_to_axial};
pub use rhombus::{ALL_RHOMBUSES, Rhombus, nearest_rhombus, unit_hex_vertex, unit_rhombus_vertices};
pub use welzl::Circle;
pub(crate) use welzl::open_hexes_enclosing_circle;
