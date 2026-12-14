//! Единый PvE-модуль (`docs/architecture.md` §9, зона владения Dev 3):
//! прямые PvE-награды `75%/25%` и Улья, цикл Аттракторов, PvE-бой Аттракторов и спавн баз Улья.

mod attractor;
mod attractor_combat;
mod hive_spawn;
mod rewards;

pub(crate) use attractor::step_attractors;
pub(crate) use attractor_combat::step_attractor_combat;
pub(crate) use hive_spawn::{
    pick_random_full_slot, pick_random_generator_slot, pick_spaced_outer_slot, spawn_hive,
};
pub(crate) use rewards::apply_hive_kill_rewards;
