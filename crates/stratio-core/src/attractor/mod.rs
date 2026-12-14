//! Подсистема разрушаемых PvE-Аттракторов с HP (`docs/architecture.md` §9).

pub mod damage;
pub mod model;
mod state;

pub use damage::{apply_damage, compute_attractor_rewards, step_attractor_combat};
pub use model::{Attractor, pick_spawn_position, pick_spawn_ring};
pub use state::AttractorState;
