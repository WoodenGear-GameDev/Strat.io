//! Контракт модуля ИИ и PvE (`docs/architecture.md` §9, `docs/roadmap.md` §0).
//! Реальная логика ботов, Улья и директора заполнения реализуется на Треке C.

use crate::command::{GameCommand, RoomAction};
use crate::config::BalanceConfig;
use crate::world::{ParticipantId, WorldState};

/// Отдельное состояние памяти ботов и таймеров PvE (хранится рядом с `WorldState`).
#[derive(Debug, Default)]
pub struct AiState;

/// Хук Фазы 1 тика: собирает приказы ботов (`GameCommand`) и системные действия (`RoomAction`).
/// Заглушка для Шага 0.1 — возвращает пустые списки и не мешает разработке Трека A.
pub fn collect_ai_commands(
    _world: &WorldState,
    _ai: &mut AiState,
    _balance: &BalanceConfig,
) -> (Vec<(ParticipantId, GameCommand)>, Vec<RoomAction>) {
    (Vec::new(), Vec::new())
}
