//! Модули базы, правило общего ребра и операции (стройка, апгрейд, ремонт, продажа).
//! Опирается на docs/architecture.md §6.

mod cascade;
mod model;
mod placement;
mod upgrade;

pub use cascade::{destroy_building, step_ruins};
pub use model::{
    ActionError, BaseGrid, Building, BuildingKind, ModuleState, RepairProgress, SlotId, TurretMode,
};
pub use placement::{adjacent_live_slots, can_place};
pub use upgrade::{
    build, can_upgrade, sell, set_barracks_mode, set_turret_mode, start_repair, step_repairs,
    upgrade,
};
