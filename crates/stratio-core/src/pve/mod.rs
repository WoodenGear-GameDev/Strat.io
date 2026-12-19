//! Единый PvE-модуль (`docs/architecture.md` §9, зона владения Dev 3):
//! прямые PvE-награды `75%/25%` и Улья, цикл и разрушение Аттракторов, спавн баз Улья.

mod attractor;
mod crystal;
mod hive_spawn;
mod rewards;

pub(crate) use attractor::{apply_attractor_damage, resolve_destroyed_attractors, step_attractors};
pub(crate) use crystal::{apply_crystal_damage, resolve_destroyed_crystals, step_crystals};
pub(crate) use hive_spawn::{
    pick_random_full_slot, pick_random_generator_slot, pick_spaced_outer_slot, spawn_hive,
};
pub(crate) use rewards::apply_hive_kill_rewards;
