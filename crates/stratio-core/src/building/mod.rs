//! Модули базы и правила их размещения на аксиальной сетке.
//! Опирается на docs/architecture.md §6 (6 видов зданий, 3 ромба, правило общего ребра).

mod model;
mod placement;

pub use model::{BaseGrid, BuildingKind, SlotId};
pub use placement::can_place;
