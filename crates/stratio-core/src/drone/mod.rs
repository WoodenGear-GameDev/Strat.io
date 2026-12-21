//! Система дронов: приказы отряда, спавн из Казарм, полярное руление и давление колец.
//! Опирается на docs/architecture.md §4, §6, §8 и §10.
//! Структуры данных (`Drone`, `DronesState`, `SquadState`, `SquadOrder`) живут в `crate::world`.

mod navigation;
mod spawner;
mod steering;

pub use spawner::total_supply_cap;
pub(crate) use spawner::step_barracks_for_base;
pub(crate) use steering::{step_drones, step_ring_pressure};
