//! Общие локальные типы ядра (`stratio-core`), не входящие в `stratio-types`.
//! Опирается на docs/architecture.md §2, §5–§6.

use serde::{Deserialize, Serialize};

/// Причина отказа действия игрока над модулями, приказами или телепортом.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ActionError {
    /// Неверный слот, скрытая цель, точка вне обзора/клиренса или модуль не поддерживает действие.
    InvalidSlot,
    /// Не хватает Энергии или Эссенции.
    NotEnoughResources,
}

/// Тип участника в игровой комнате: живой игрок или PvP-бот.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ParticipantKind {
    Human,
    Bot,
}
