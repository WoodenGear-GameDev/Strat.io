//! Физика перемещения баз: Движки, гравитация 3 колец, скольжение дисками и Гиперпрыжок.
//! Опирается на docs/architecture.md §4, §7 и §8.
//! Геометрия колец вынесена в `arena.rs`, обзор — в `vision.rs`, щит-пуш дронов — в `combat/shields.rs`.

mod engine;
mod push;
mod teleport;

pub use engine::{base_move_speed, min_ring_target_radius};
pub(crate) use engine::{clamp_base_target, step_base_movements};
pub use push::{BaseDisk, collect_base_disks, collect_disks_from_nodes};
pub use teleport::{can_teleport_to, teleport_cost};
pub(crate) use teleport::start_teleport;
