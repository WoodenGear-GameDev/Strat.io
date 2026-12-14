//! Дроны 3 типов, спавн в Казармах, полярное руление и поле давления 3 колец.
//! Опирается на docs/architecture.md §4, §5, §6 и §8.

mod model;
mod spawner;
mod state;
mod steering;

pub use model::{Drone, DroneKind, DroneState, SquadOrder, SquadTarget};
pub use spawner::step_barracks_spawns;
pub use state::{DronesState, SquadState};
pub use steering::{dock_radius, ring_of_point, sample_polar_arc, step_drones};
