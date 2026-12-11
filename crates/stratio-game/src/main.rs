//! Data Plane: игровая нода 20 Гц (`docs/network_and_meta.md`, Шаг A.4).
//! Минимальный каркас для проверки сборки workspace на Шаге 0.1.

use stratio_core::ai::{collect_ai_commands, AiState};
use stratio_core::config::BalanceConfig;
use stratio_core::world::WorldState;

fn main() {
    let world = WorldState::default();
    let mut ai = AiState::default();
    let balance = BalanceConfig::embedded();
    let (_cmds, _actions) = collect_ai_commands(&world, &mut ai, &balance);
    println!("stratio-game: каркас Шага 0.1 (tick={})", world.tick);
}
