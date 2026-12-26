//! Энергетический калькулятор PvP-бота: боевой и телепортный резервы (`EnergyBudget`),
//! ожидаемый расход энергии по `duty cycle` (`estimate_energy_drain`) и страховочный резерв
//! для атакующего/позиционного Гиперпрыжка (`attack_tp_reserve`).

use crate::building;
use crate::config::{BalanceConfig, BotArchetypeConfig};
use crate::movement;
use crate::world::PlayerBase;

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
    let in_combat = base.combat.last_attacked_sec < balance.ai.missions.defend_home_window_sec * 2.0;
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

/// Оценивает ожидаемое потребление энергии по реалистичному `duty cycle` Турелей и Казарм.
pub fn estimate_energy_drain(
    base: &PlayerBase,
    budget: &EnergyBudget,
    balance: &BalanceConfig,
) -> f32 {
    let cfg = &balance.ai.base_build;
    let mut drain = budget.turret_eps * cfg.turret_duty_cycle;
    let spawn_sec = balance.buildings.barracks.spawn_sec.max(0.2);
    let raider_hp = balance.drones.raider.hp.max(1.0);
    for b in base.grid.buildings().values() {
        if let Some(drone_kind) = b.barracks_drone() {
            let d_spec = balance.drones.spec(drone_kind);
            // При едином шаге `spawn_sec` более живучие дроны гибнут и переспавниваются реже:
            // масштабируем долю работы Казармы через `sqrt(raider_hp / drone_hp)` (как в Ланчестере).
            let survival_factor = (raider_hp / d_spec.hp.max(1.0)).sqrt();
            drain += (d_spec.cost / spawn_sec) * cfg.barracks_duty_cycle * survival_factor;
        }
    }
    drain
}

/// Динамический остаток энергии после неэкстренного ТП: `attack_tp_post_turret_sec`
/// огня турелей плюс `50%` оценочной цены защитного побега на `Lv2+`.
pub fn attack_tp_reserve(budget: &EnergyBudget, balance: &BalanceConfig) -> f32 {
    budget.turret_eps * balance.ai.mobility.attack_tp_post_turret_sec + budget.escape_tp_cost * 0.5
}
