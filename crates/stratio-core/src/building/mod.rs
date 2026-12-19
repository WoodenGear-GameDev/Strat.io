//! Модули базы, правило общего ребра, расчёт цен, операции и BFS-разрушение (`docs/architecture.md` §6).

mod actions;
mod costs;
mod destruction;
mod model;
mod placement;

pub use actions::{
    build, can_upgrade, sell, set_barracks_mode, set_turret_mode, start_repair, upgrade,
};
pub(crate) use actions::step_repairs;
pub use costs::{
    build_cost, can_start_repair, effective_energy_cap, energy_cap, income_per_sec,
    repair_heal_amount, sell_refund, upgrade_cost,
};
pub use destruction::is_safe_to_sell;
pub(crate) use destruction::{destroy_building, step_ruins};
pub use model::{BaseGrid, Building, ModuleState, RepairProgress};
pub use placement::{HEX_EDGE_OFFSETS, can_place};
