//! Личная память PvP-бота и общие расчётные показатели (бюджет энергии, мощь своих турелей),
//! вычисляемые один раз за цикл решения вместо дублирования между подмодулями `pvp_bot`.

use std::collections::BTreeMap;

use crate::building;
use crate::config::{BalanceConfig, BotArchetypeConfig};
use crate::movement;
use stratio_types::{BuildingKind, SlotId};
use crate::world::PlayerBase;

use super::missions::SquadMission;
use super::perception::{self, Point, SeenBase};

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

/// Снимок энергетического бюджета базы на текущий цикл решения (считается 1 раз и передаётся в подмодули).
#[derive(Clone, Copy)]
pub struct EnergyBudget {
    pub in_combat: bool,
    pub cap: f32,
    pub energy_ratio: f32,
    pub reserve: f32,
    pub spendable: f32,
    pub turret_eps: f32,
    pub escape_tp_cost: f32,
}

/// Вычисляет `EnergyBudget` один раз за тик решения: боевой резерв турелей + резерв на побег ТП (Lv2–3).
pub fn compute_energy_budget(
    base: &PlayerBase,
    arch: &BotArchetypeConfig,
    balance: &BalanceConfig,
) -> EnergyBudget {
    let cfg = &balance.ai.base_build;
    let in_combat = base.combat.last_attacked_sec < balance.ai.tactics.defend_home_window_sec * 2.0;
    let cap = building::energy_cap(&base.grid, balance).max(1.0);
    let energy = base.economy.energy();
    let energy_ratio = energy / cap;

    let mut turret_eps = 0.0_f32;
    for b in base.grid.buildings().values() {
        if let Some(mode) = b.turret_mode() {
            let stats = balance.combat.turret_level_stats(mode, b.level);
            turret_eps += stats.shot_cost * stats.fire_rate;
        }
    }

    let escape_tp_cost = if base.grid.hq_level() >= 2 {
        movement::teleport_cost(
            &base.grid,
            base.x,
            base.y,
            base.x + cfg.escape_tp_estimate_dist_px,
            base.y,
            balance,
        )
    } else {
        0.0
    };

    let reserve = if !in_combat && base.grid.buildings().len() < cfg.early_no_reserve_buildings {
        0.0
    } else {
        let sec = if in_combat {
            arch.role.turret_reserve_sec
        } else {
            arch.role.turret_reserve_sec * cfg.idle_reserve_mult
        };
        let turret_reserve = turret_eps * sec;
        if base.grid.hq_level() <= 1 {
            turret_reserve.min(cap * cfg.lv1_reserve_cap_ratio)
        } else {
            let tp_reserve = escape_tp_cost * cfg.escape_tp_reserve_ratio;
            (turret_reserve + tp_reserve).min(cap * cfg.lv23_reserve_cap_ratio)
        }
    };

    EnergyBudget {
        in_combat,
        cap,
        energy_ratio,
        reserve,
        spendable: (energy - reserve).max(0.0),
        turret_eps,
        escape_tp_cost,
    }
}

/// Суммарная боевая мощь всех своих живых Турелей базы `base`.
pub fn my_turret_power(base: &PlayerBase, balance: &BalanceConfig) -> f32 {
    base.grid
        .buildings()
        .values()
        .filter(|b| b.turret_mode().is_some())
        .map(|b| perception::turret_power_of_level(b.level, balance))
        .sum()
}
