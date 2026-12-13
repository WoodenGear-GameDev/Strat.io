//! Экономика участника: Энергия (с потолком `energy_cap`), Эссенция, пассивный доход и расчёт цен (`1.45^N`).
//! Опирается на docs/architecture.md §6.

use crate::building::{BaseGrid, BuildingKind};
use crate::config::BalanceConfig;

/// Текущие запасы ресурсов одного игрока/участника.
pub struct EconomyState {
    /// Основной ресурс (генерация, стройка, апгрейд, ремонт).
    pub energy: f32,
    /// Трофейный ресурс (апгрейд Ядра, Узлы, Движки).
    pub essence: f32,
}

/// Стоимость постройки или апгрейда в двух ресурсах.
#[derive(Clone, Copy)]
pub struct ResourceCost {
    pub energy: f32,
    pub essence: f32,
}

impl EconomyState {
    /// Создаёт стартовую экономику с `starting_energy` из `balance/economy.toml` и `0` Эссенции.
    pub fn new(balance: &BalanceConfig) -> Self {
        Self {
            energy: balance.economy.starting_energy,
            essence: 0.0,
        }
    }

    /// Проверяет, хватает ли ресурсов на оплату `cost`.
    pub fn can_afford(&self, cost: ResourceCost) -> bool {
        self.energy >= cost.energy && self.essence >= cost.essence
    }

    /// Списывает `cost`, если ресурсов хватает. Возвращает `true` при успешной оплате.
    pub fn spend(&mut self, cost: ResourceCost) -> bool {
        if !self.can_afford(cost) {
            return false;
        }
        self.energy -= cost.energy;
        self.essence -= cost.essence;
        true
    }

    /// Шаг пассивной генерации Энергии за `dt_sec` (до потолка `energy_cap`).
    pub fn step_income(&mut self, grid: &BaseGrid, balance: &BalanceConfig, dt_sec: f32) {
        if dt_sec <= 0.0 {
            return;
        }
        let income = income_per_sec(grid, balance);
        self.add_energy(income * dt_sec, grid, balance);
    }

    /// Начисляет `amount` Энергии, не превышая потолок `energy_cap` базы.
    pub fn add_energy(&mut self, amount: f32, grid: &BaseGrid, balance: &BalanceConfig) {
        if amount <= 0.0 {
            return;
        }
        let cap = energy_cap(grid, balance);
        self.energy = (self.energy + amount).min(cap);
    }
}

/// Вычисляет суммарный базовый лимит Энергии `energy_cap` по всем живым модулям базы.
pub fn energy_cap(grid: &BaseGrid, balance: &BalanceConfig) -> f32 {
    let mut total = 0.0;
    for building in grid.buildings().values() {
        total += balance.buildings.level(building.kind, building.level).energy_cap;
    }
    total
}

/// Вычисляет суммарную пассивную генерацию Энергии (в секунду) по всем живым модулям базы.
pub fn income_per_sec(grid: &BaseGrid, balance: &BalanceConfig) -> f32 {
    let mut total = 0.0;
    for building in grid.buildings().values() {
        total += balance
            .buildings
            .level(building.kind, building.level)
            .income_per_sec;
    }
    total
}

/// Вычисляет стоимость постройки нового модуля Lv1 с учётом экспоненциального множителя `1.45^N`
/// для Эссенции Узлов и Движков (цена в Энергии всегда фиксирована).
pub fn build_cost(grid: &BaseGrid, kind: BuildingKind, balance: &BalanceConfig) -> ResourceCost {
    let lv1 = balance.buildings.level(kind, 1);
    let essence = match kind {
        BuildingKind::Node => {
            let count = grid.count_kind(BuildingKind::Node) as i32;
            (lv1.essence_cost * balance.buildings.node_cost_mult.powi(count)).round()
        }
        BuildingKind::Engine => {
            let count = grid.count_kind(BuildingKind::Engine) as i32;
            (lv1.essence_cost * balance.buildings.engine_cost_mult.powi(count)).round()
        }
        _ => lv1.essence_cost,
    };

    ResourceCost {
        energy: lv1.cost,
        essence,
    }
}

/// Возвращает фиксированную стоимость апгрейда модуля `kind` на целевой уровень `next_level` (`2` или `3`).
pub fn upgrade_cost(kind: BuildingKind, next_level: u8, balance: &BalanceConfig) -> ResourceCost {
    let spec = balance.buildings.level(kind, next_level);
    ResourceCost {
        energy: spec.cost,
        essence: spec.essence_cost,
    }
}
