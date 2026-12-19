//! Система дронов: приказы отряда, спавн из Казарм, полярное руление и давление колец.
//! Опирается на docs/architecture.md §4, §6, §8 и §10.
//! Структуры данных (`Drone`, `DronesState`, `SquadState`, `SquadOrder`) живут в `crate::world`.

mod navigation;
mod orders;
mod spawner;
mod steering;

pub use orders::total_supply_cap;
pub(crate) use orders::{
    clear_empty_squad_orders, order_squad_attractor, order_squad_crystal, order_squad_entity,
    order_squad_point, recall_squad_home, retarget_squads,
};
pub(crate) use spawner::step_barracks_for_base;
pub use steering::dock_radius;
pub(crate) use steering::step_drones;
