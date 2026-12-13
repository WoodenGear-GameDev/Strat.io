//! Состояние мира комнаты и спавн игроков по спирали подсолнуха.
//! Опирается на docs/architecture.md §5 и §7.

mod spawn;
mod state;

pub use spawn::{SpawnPoint, generate_sunflower_points, pick_spawn_point};
pub use state::{BaseMotion, BaseShield, PlayerBase, WorldState};
