//! Физика перемещения баз: Движки, гравитация 3 колец, скольжение дисками и Гиперпрыжок.
//! Опирается на docs/architecture.md §4, §7 и §8.
//! Геометрия колец вынесена в `arena.rs`, обзор — в `vision.rs`, щит-пуш дронов — в `combat/shields.rs`.

mod engine;
mod push;
mod teleport;

pub use engine::base_move_speed;
pub(crate) use engine::{set_base_move, step_base_movements};
pub use push::{BaseDisk, collect_base_disks};
pub(crate) use push::push_crystals_out_of_bases;
pub use teleport::{can_teleport_to, teleport_cost};
pub(crate) use teleport::start_teleport;
