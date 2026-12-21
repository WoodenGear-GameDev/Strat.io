//! Единый PvE-модуль (`docs/architecture.md` §9, зона владения Dev 3):
//! цикл спавна и урона Аттракторов и золотых кристаллов (награды и удаление — в `combat/destroy.rs`).

mod attractor;
mod crystal;

pub(crate) use attractor::{apply_attractor_damage, step_attractors};
pub(crate) use crystal::{apply_crystal_damage, step_crystals};
