//! Серверный туман войны (`visibility/fog.rs`): фильтрация `WorldSnapshot` по кругам обзора,
//! глобальные исключения (Топ-3, `intruder_ping`, красный туман), типобезопасный кодек слотов/типов
//! и `MatchLeaderboard`.

mod fog;

pub use fog::{
    build_match_leaderboard, build_player_snapshot, collect_global_markers, decode_building_kind,
    decode_drone_kind, decode_slot, decode_turret_mode,
};
