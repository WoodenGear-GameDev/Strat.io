//! Контракты команд игроков/ботов (`GameCommand`) и системных действий (`RoomAction`).
//! Опирается на `docs/architecture.md` §8–9 и `docs/roadmap.md` §0.

use serde::{Deserialize, Serialize};

use crate::world::{BuildingKind, BuildingMode, EntityId, HexSlot, ParticipantId, SquadTarget};

/// Единая команда игрового действия — используется и живыми игроками, и ботами.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum GameCommand {
    /// Построить модуль в указанном слоте базы.
    Build {
        q: i16,
        r: i16,
        slot: HexSlot,
        kind: BuildingKind,
    },
    /// Улучшить существующий модуль на +1 уровень.
    Upgrade { q: i16, r: i16, slot: HexSlot },
    /// Запустить плавный ремонт повреждённого модуля.
    Repair { q: i16, r: i16, slot: HexSlot },
    /// Добровольно продать модуль (Ядро продать нельзя).
    Sell { q: i16, r: i16, slot: HexSlot },
    /// Изменить режим работы Турели (`0..=2`) или Казармы (пауза / тип дрона).
    SetBuildingMode {
        q: i16,
        r: i16,
        slot: HexSlot,
        mode: BuildingMode,
    },
    /// Назначить единую цель боевого отряда.
    SquadOrder(SquadTarget),
    /// Переключить тумблер автоподкрепления новых дронов.
    SquadSetAutoReinforce(bool),
    /// Сбросить внешнюю цель и вернуть всех дронов в гарнизон базы.
    SquadRecallHome,
    /// Задать точку движения базы на Движках.
    BaseMove { x: f32, y: f32 },
    /// Запустить зарядку Гиперпрыжка в указанную точку.
    BaseTeleport { x: f32, y: f32 },
    /// Установить или снять ручной фокус огня базы/отряда.
    SetFocus(Option<EntityId>),
}

/// Системное действие жизненного цикла, недоступное игрокам.
/// Возвращается из `ai::collect_ai_commands` и исполняется в Фазе 1 тика.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum RoomAction {
    /// Добавить нового PvP-бота по профилю из `balance/ai.toml`.
    SpawnPvpBot { profile_id: u8, nickname: String },
    /// Плавно вывести бота из комнаты (например, при заходе живого игрока).
    DespawnBot { participant_id: ParticipantId },
    /// Запустить появление разрушаемого Аттрактора в указанном кольце.
    SpawnAttractor { ring: u8, x: f32, y: f32 },
    /// Создать базу системного Улья в указанной точке.
    SpawnHiveBase { hive_index: u8, x: f32, y: f32 },
}
