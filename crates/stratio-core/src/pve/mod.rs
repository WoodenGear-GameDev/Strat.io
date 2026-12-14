//! Общие PvE-правила ядра Stratio (`docs/architecture.md` §9).

pub mod rewards;

pub use rewards::{split_pve_reward, PveRewardPayout};
