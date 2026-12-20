//! Единый PvE-модуль (`docs/architecture.md` §9, зона владения Dev 3):
//! прямые PvE-награды `75%/25%`, цикл и разрушение Аттракторов и золотых кристаллов.

mod attractor;
mod crystal;
mod rewards;

pub(crate) use attractor::{apply_attractor_damage, resolve_destroyed_attractors, step_attractors};
pub(crate) use crystal::{apply_crystal_damage, resolve_destroyed_crystals, step_crystals};
