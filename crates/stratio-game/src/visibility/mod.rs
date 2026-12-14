//! Серверный туман войны (`visibility/fog.rs`): фильтрация `WorldSnapshot` по кругам обзора,
//! глобальные исключения (Топ-3, `intruder_ping`, красный туман), кодек слотов и `MatchLeaderboard`.

mod fog;

pub use fog::{
    build_match_leaderboard, build_player_snapshot, collect_global_markers, decode_slot,
    degrade_hidden_squad_targets,
};
