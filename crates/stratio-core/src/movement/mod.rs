//! Движение баз (Движки, гравитация 3 колец, скольжение дисками, щиты, Гиперпрыжок и обзор).
//! Опирается на docs/architecture.md §4, §7 и §8.

mod engine;
mod push;
mod rings;
mod teleport;

pub use engine::{
    BaseMotion, base_move_speed, carry_patrol_drones, clamp_base_target, set_base_move,
    step_base_move, step_base_movements,
};
pub use push::{BaseDisk, collect_base_disks, compute_base_push_deltas, push_drones_out_of_shields};
pub use rings::{equilibrium_radius, min_ring_border, step_mass_gravity, zone_radius};
pub use teleport::{
    VisionArea, can_teleport_to, collect_player_vision, pull_patrol_for_teleport, start_teleport,
    teleport_cost,
};
