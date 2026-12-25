//! Личная память PvP-бота (живёт внутри `AiState`, вне `WorldState`).

use std::collections::BTreeMap;

use stratio_types::{BuildingKind, SlotId};

use super::missions::SquadMission;
use super::perception::{Point, SeenBase};

/// Текущий контур внимания бота (имитация положения камеры игрока).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FocusArea {
    Base,
    Squad,
}

/// Зачем база стремится к точке (позволяет обновлять подвижные цели и не объезжать цель атаки).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BaseGoalKind {
    /// Побег/кайт от угрозы.
    Escape,
    /// Подлёт к Аттрактору с указанным `id`.
    Beacon(u32),
    /// Сближение со слабой базой с указанным `id`.
    AttackBase(u32),
    /// Позиционный выход `border_bully` к внутренней границе кольца.
    CampBorder,
}

/// Текущая цель перемещения базы: задаётся в `positioning.rs`, исполняется навигатором `mobility.rs`.
#[derive(Clone, Copy)]
pub struct BaseMoveGoal {
    pub kind: BaseGoalKind,
    /// Конечная точка, к которой база хочет добраться.
    pub target: Point,
    /// Дистанция до `target`, на которой считаем, что база уже на позиции.
    pub stop_dist: f32,
    /// Флаг срочности: разрешить трату энергии в ноль на ТП (без резерва) и ходить до турелей.
    pub spend_all_energy: bool,
    /// Сначала пробовать уйти на Движках, не сжигая ТП (при достаточной скорости и умеренных потерях).
    pub prefer_engines: bool,
    /// Сколько секунд удерживать цель побега, чтобы не метаться из стороны в сторону.
    pub hold_sec: f32,
}

/// Одноразовое намерение построить `kind` в только что освобождённый через `Sell` целый гекс `slot`.
#[derive(Clone, Copy)]
pub struct PendingReplace {
    pub slot: SlotId,
    pub kind: BuildingKind,
}

/// Персональная память одного PvP-бота (живёт внутри `AiState`, вне `WorldState`).
pub struct BotMemory {
    pub archetype_idx: usize,
    pub decision_timer_sec: f32,
    pub barracks_adapt_timer_sec: f32,
    pub turret_mode_cooldown_sec: f32,
    pub teleport_cooldown_sec: f32,
    pub focus: FocusArea,
    pub actions_in_focus: u8,
    pub pending_replace: Option<PendingReplace>,
    pub move_goal: Option<BaseMoveGoal>,
    pub seen_bases: BTreeMap<u32, SeenBase>,
    /// Суммарное HP живых зданий на прошлом тике (для честной скорости потери прочности).
    pub prev_total_hp: f32,
    /// Опорное «довоенное» суммарное HP базы (замораживается на время атаки, чтобы снос модулей не отскакивал к 100%).
    pub combat_peak_hp: f32,
    /// Доля оставшейся довоенной прочности базы (`0.0..=1.0`).
    pub combat_retained_ratio: f32,
    pub hp_loss_per_sec: f32,
    pub combat_ready: bool,
    pub mission: SquadMission,
    pub mission_score: f32,
    pub mission_hold_sec: f32,
    pub last_order_age_sec: f32,
    pub scout_angle: f32,
}
