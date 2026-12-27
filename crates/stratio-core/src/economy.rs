//! Инкапсулированный кошелёк участника: Энергия и Эссенция (`docs/architecture.md` §6).
//! Не зависит от `BaseGrid` и `building/` — формулы расчёта цен и потолка `energy_cap` живут
//! в доменах конкретных действий (`building::costs`, `movement::teleport` и т. д.),
//! а списание и начисление ресурсов всегда идут через методы `EconomyState`.

use serde::{Deserialize, Serialize};

use crate::config::BalanceConfig;
use crate::types::ActionError;

/// Стоимость действия в двух ресурсах (возвращается формулами конкретных доменов).
#[derive(Clone, Copy, Debug)]
pub struct ResourceCost {
    pub energy: f32,
    pub essence: f32,
}

/// Текущие запасы ресурсов одного игрока/участника (поля приватны — мутации только через методы).
#[derive(Clone, Copy, Serialize, Deserialize)]
pub struct EconomyState {
    energy: f32,
    essence: f32,
}

impl EconomyState {
    /// Создаёт стартовую экономику с `starting_energy` из `balance/economy.toml` и `0` Эссенции.
    pub fn new(balance: &BalanceConfig) -> Self {
        Self {
            energy: balance.economy.starting_energy,
            essence: 0.0,
        }
    }

    /// Создаёт кошелёк с явными значениями (для клиентской проекции).
    pub fn from_values(energy: f32, essence: f32) -> Self {
        Self {
            energy: energy.max(0.0),
            essence: essence.max(0.0),
        }
    }

    pub fn energy(&self) -> f32 {
        self.energy
    }

    pub fn essence(&self) -> f32 {
        self.essence
    }

    /// Проверяет, хватает ли ресурсов на оплату `cost`.
    pub fn can_afford(&self, cost: ResourceCost) -> bool {
        self.energy >= cost.energy && self.essence >= cost.essence
    }

    /// Списывает `cost` целиком или возвращает `Err(ActionError::NotEnoughResources)`.
    pub fn try_spend(&mut self, cost: ResourceCost) -> Result<(), ActionError> {
        if !self.can_afford(cost) {
            return Err(ActionError::NotEnoughResources);
        }
        self.energy = (self.energy - cost.energy).max(0.0);
        self.essence = (self.essence - cost.essence).max(0.0);
        Ok(())
    }

    /// Списывает только Энергию (выстрел Турели, спавн дрона, ремонт). Возвращает `true` при успехе.
    pub fn spend_energy(&mut self, amount: f32) -> bool {
        if amount <= 0.0 {
            return true;
        }
        if self.energy < amount {
            return false;
        }
        self.energy = (self.energy - amount).max(0.0);
        true
    }

    /// Начисляет `amount` Энергии от Генераторов/продажи до потолка `energy_cap`.
    /// Если текущий запас уже выше потолка (оверкап от наград), накопленный запас не срезается.
    pub fn add_energy(&mut self, amount: f32, energy_cap: f32) {
        let cap = energy_cap.max(0.0);
        if amount <= 0.0 || self.energy >= cap {
            return;
        }
        self.energy = (self.energy + amount).min(cap);
    }

    /// Начисляет наградную Энергию сверх потолка `energy_cap` (кристаллы, PvE, убийства).
    pub fn add_bonus_energy(&mut self, amount: f32) {
        if amount > 0.0 {
            self.energy += amount;
        }
    }

    /// Начисляет `amount` Эссенции (без верхнего потолка).
    pub fn add_essence(&mut self, amount: f32) {
        if amount > 0.0 {
            self.essence += amount;
        }
    }

    /// Возвращает ресурсы (например, при продаже модуля) с ограничением Энергии по `energy_cap`.
    pub fn refund(&mut self, cost: ResourceCost, energy_cap: f32) {
        self.add_energy(cost.energy, energy_cap);
        self.add_essence(cost.essence);
    }
}
