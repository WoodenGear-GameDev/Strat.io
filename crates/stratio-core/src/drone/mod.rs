//! Дроны 3 типов, спавн в Казармах, полярное руление и поле давления 3 колец.
//! Опирается на docs/architecture.md §4, §5, §6 и §8.

mod model;
mod spawner;
mod steering;

pub use model::{Drone, DroneKind, DroneRole, SquadTarget};
pub use spawner::step_barracks_spawns;
pub use steering::{BaseSteeringInfo, dock_radius, sample_polar_arc, step_drones};
