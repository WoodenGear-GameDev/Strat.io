//! Операции жизненного цикла модулей: стройка, апгрейд, продажа, ремонт и режимы Казармы/Турели.
//! Все операции возвращают `Result<_, ActionError>`, исключая двойную валидацию в сетевом слое.

use crate::config::BalanceConfig;
use crate::economy::{EconomyState, ResourceCost};
use crate::types::{ActionError};
use stratio_types::{BuildingKind, DroneKind, SlotId, TurretMode};

use super::costs;
use super::destruction;
use super::model::{BaseGrid, Building, ModuleState, RepairProgress};
use super::placement;

/// Унифицированное действие игрока или бота над модулями своей базы (общий контракт сервера и WASM).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BaseAction {
    Build(SlotId, BuildingKind),
    Upgrade(SlotId),
    Repair(SlotId),
    Sell(SlotId),
    SetBarracksMode(SlotId, DroneKind),
    SetTurretMode(SlotId, TurretMode),
}

/// Результат предварительной проверки `check_base_action` для подсветки, кнопок HUD и бейджей.
/// Значения `energy_delta` и `essence_delta` знаковые: отрицательные — списание, положительные — возврат.
#[derive(Clone, Copy, Debug)]
pub struct ActionPreview {
    pub energy_delta: f32,
    pub essence_delta: f32,
    pub affordable: bool,
}

/// Статус доступности кнопки стройки для HUD (единый источник правды уровня Ядра и цены).
#[derive(Clone, Copy, Debug)]
pub struct BuildToolStatus {
    pub cost: ResourceCost,
    pub required_hq_level: u8,
    pub unlocked: bool,
    pub can_afford: bool,
}

/// Рассчитывает цену, требуемый уровень Ядра, факт открытия и доступность кнопки стройки.
pub fn check_build_tool(
    grid: &BaseGrid,
    economy: &EconomyState,
    is_teleporting: bool,
    kind: BuildingKind,
    balance: &BalanceConfig,
) -> BuildToolStatus {
    let cost = costs::build_cost(grid, kind, balance);
    let required_hq_level = placement::required_hq_level(kind);
    let unlocked = grid.hq_level() >= required_hq_level;
    let can_afford = !is_teleporting && unlocked && economy.can_afford(cost);
    BuildToolStatus {
        cost,
        required_hq_level,
        unlocked,
        can_afford,
    }
}

/// Побочный эффект применения `apply_base_action` для серверной комнаты (`command.rs`).
#[derive(Default)]
pub struct BaseActionOutcome {
    /// Список всех удалённых слотов при `Sell` (проданный первым + каскадно отвалившиеся).
    pub removed_slots: Vec<(SlotId, Building)>,
    /// `true`, если был успешно улучшен уровень Ядра (`Hq`).
    pub upgraded_hq: bool,
}

/// Чистая проверка правила и расчёт стоимости/возврата для `BaseAction` без мутации мира.
/// Во время активной зарядки Гиперпрыжка (`is_teleporting == true`) цены возвращаются для HUD,
/// но `affordable` принудительно выставляется в `false`.
pub fn check_base_action(
    grid: &BaseGrid,
    economy: &EconomyState,
    is_teleporting: bool,
    action: BaseAction,
    balance: &BalanceConfig,
) -> Result<ActionPreview, ActionError> {
    let preview = match action {
        BaseAction::Build(slot, kind) => {
            if !placement::can_place(grid, slot, kind) {
                return Err(ActionError::InvalidSlot);
            }
            let cost = costs::build_cost(grid, kind, balance);
            Ok(ActionPreview {
                energy_delta: -cost.energy,
                essence_delta: -cost.essence,
                affordable: economy.can_afford(cost),
            })
        }
        BaseAction::Upgrade(slot) => {
            let building = grid.buildings().get(&slot).ok_or(ActionError::InvalidSlot)?;
            if building.level >= max_allowed_level(building.kind, grid.hq_level()) {
                return Err(ActionError::InvalidSlot);
            }
            let cost = costs::upgrade_cost(building.kind, building.level + 1, balance);
            Ok(ActionPreview {
                energy_delta: -cost.energy,
                essence_delta: -cost.essence,
                affordable: economy.can_afford(cost),
            })
        }
        BaseAction::Repair(slot) => {
            let building = grid.buildings().get(&slot).ok_or(ActionError::InvalidSlot)?;
            if building.repair.is_some()
                || building.max_hp - building.hp < costs::MIN_REPAIR_HEAL_HP
            {
                return Err(ActionError::InvalidSlot);
            }
            let missing_hp = building.max_hp - building.hp;
            if let Some(heal) = costs::repair_heal_amount(missing_hp, economy.energy(), balance) {
                let energy = (heal * balance.economy.repair_energy_per_hp).ceil();
                Ok(ActionPreview {
                    energy_delta: -energy,
                    essence_delta: 0.0,
                    affordable: true,
                })
            } else {
                let full_energy = costs::repair_cost(building, balance).ceil();
                Ok(ActionPreview {
                    energy_delta: -full_energy,
                    essence_delta: 0.0,
                    affordable: false,
                })
            }
        }
        BaseAction::Sell(slot) => {
            let building = grid
                .buildings()
                .get(&slot)
                .filter(|b| b.kind != BuildingKind::Hq)
                .ok_or(ActionError::InvalidSlot)?;
            let refund = costs::sell_refund(building, balance);
            Ok(ActionPreview {
                energy_delta: refund.energy,
                essence_delta: refund.essence,
                affordable: true,
            })
        }
        BaseAction::SetBarracksMode(slot, drone_kind) => {
            let building = grid.buildings().get(&slot).ok_or(ActionError::InvalidSlot)?;
            if !matches!(building.state, ModuleState::Barracks { .. })
                || building.level < balance.drones.spec(drone_kind).min_barracks_level
            {
                return Err(ActionError::InvalidSlot);
            }
            Ok(ActionPreview {
                energy_delta: 0.0,
                essence_delta: 0.0,
                affordable: true,
            })
        }
        BaseAction::SetTurretMode(slot, mode) => {
            let building = grid.buildings().get(&slot).ok_or(ActionError::InvalidSlot)?;
            if !matches!(building.state, ModuleState::Turret { .. })
                || building.level < balance.combat.turret_mode(mode).min_level
            {
                return Err(ActionError::InvalidSlot);
            }
            Ok(ActionPreview {
                energy_delta: 0.0,
                essence_delta: 0.0,
                affordable: true,
            })
        }
    };
    preview.map(|mut p| {
        if is_teleporting {
            p.affordable = false;
        }
        p
    })
}

/// Единое применение `BaseAction` к сетке и экономике (используется и сервером, и WASM-предиктом).
pub fn apply_base_action(
    grid: &mut BaseGrid,
    economy: &mut EconomyState,
    is_teleporting: bool,
    action: BaseAction,
    balance: &BalanceConfig,
) -> Result<BaseActionOutcome, ActionError> {
    if is_teleporting {
        return Err(ActionError::InvalidSlot);
    }
    let mut outcome = BaseActionOutcome::default();
    match action {
        BaseAction::Build(slot, kind) => build(grid, economy, slot, kind, balance)?,
        BaseAction::Upgrade(slot) => {
            let kind = upgrade(grid, economy, slot, balance)?;
            outcome.upgraded_hq = kind == BuildingKind::Hq;
        }
        BaseAction::Repair(slot) => start_repair(grid, economy, slot, balance)?,
        BaseAction::Sell(slot) => {
            outcome.removed_slots = sell(grid, economy, slot, balance)?;
        }
        BaseAction::SetBarracksMode(slot, drone_kind) => {
            set_barracks_mode(grid, slot, drone_kind, balance)?;
        }
        BaseAction::SetTurretMode(slot, mode) => {
            set_turret_mode(grid, slot, mode, balance)?;
        }
    }
    Ok(outcome)
}

/// Строит новый модуль Lv1 в слот `slot`, списывая стоимость (включая `1.45^N` для Узлов и Движков).
pub fn build(
    grid: &mut BaseGrid,
    economy: &mut EconomyState,
    slot: SlotId,
    kind: BuildingKind,
    balance: &BalanceConfig,
) -> Result<(), ActionError> {
    if !placement::can_place(grid, slot, kind) {
        return Err(ActionError::InvalidSlot);
    }
    let cost = costs::build_cost(grid, kind, balance);
    economy.try_spend(cost)?;

    let lv1_hp = balance.buildings.level(kind, 1).hp;
    grid.buildings_mut().insert(
        slot,
        Building::new_lv1(kind, lv1_hp, cost.energy, cost.essence, balance),
    );
    if kind == BuildingKind::Node {
        grid.rebuild_open_hexes(balance);
    }
    Ok(())
}

/// Проверяет, доступен ли апгрейд модуля в слоте `slot` по правилам уровней (`min(hq_lvl + 1, 3)`).
pub fn can_upgrade(grid: &BaseGrid, slot: SlotId) -> bool {
    let Some(building) = grid.buildings().get(&slot) else {
        return false;
    };
    building.level < max_allowed_level(building.kind, grid.hq_level())
}

/// Улучшает модуль в слоте `slot` на `+1` уровень; возвращает вид улучшенного модуля (`Ok(kind)`).
pub fn upgrade(
    grid: &mut BaseGrid,
    economy: &mut EconomyState,
    slot: SlotId,
    balance: &BalanceConfig,
) -> Result<BuildingKind, ActionError> {
    let building = grid.buildings().get(&slot).ok_or(ActionError::InvalidSlot)?;
    if building.level >= max_allowed_level(building.kind, grid.hq_level()) {
        return Err(ActionError::InvalidSlot);
    }
    let (kind, next_level) = (building.kind, building.level + 1);
    let cost = costs::upgrade_cost(kind, next_level, balance);
    economy.try_spend(cost)?;

    let next_spec = balance.buildings.level(kind, next_level);
    let building = grid.buildings_mut().get_mut(&slot).expect("слот проверен выше");
    let hp_gain = (next_spec.hp - building.max_hp).max(0.0);
    building.level = next_level;
    building.max_hp = next_spec.hp;
    building.hp = (building.hp + hp_gain).min(next_spec.hp);
    building.energy_invested += cost.energy;
    building.essence_invested += cost.essence;
    if kind == BuildingKind::Hq {
        grid.rebuild_open_hexes(balance);
    }
    Ok(kind)
}

/// Добровольно продаёт модуль в слоте `slot` (Ядро продать нельзя).
/// Возвращает список всех удалённых слотов (проданный первым + все каскадно отвалившиеся)
/// без создания руин; возврат ресурсов начисляется только за сам проданный модуль.
pub fn sell(
    grid: &mut BaseGrid,
    economy: &mut EconomyState,
    slot: SlotId,
    balance: &BalanceConfig,
) -> Result<Vec<(SlotId, Building)>, ActionError> {
    if grid
        .buildings()
        .get(&slot)
        .is_none_or(|b| b.kind == BuildingKind::Hq)
    {
        return Err(ActionError::InvalidSlot);
    }

    let (removed, collapsed) = destruction::remove_and_collapse(grid, slot, balance)
        .expect("слот проверен выше");

    let refund = costs::sell_refund(&removed, balance);
    let cap = costs::energy_cap(grid, balance);
    economy.refund(refund, cap);

    let mut all_removed = Vec::with_capacity(1 + collapsed.len());
    all_removed.push((slot, removed));
    all_removed.extend(collapsed);
    Ok(all_removed)
}

/// Запускает плавный ремонт повреждённого модуля в слоте `slot` (если хватает хотя бы на `0.5` HP).
pub fn start_repair(
    grid: &mut BaseGrid,
    economy: &mut EconomyState,
    slot: SlotId,
    balance: &BalanceConfig,
) -> Result<(), ActionError> {
    let Some(building) = grid.buildings_mut().get_mut(&slot) else {
        return Err(ActionError::InvalidSlot);
    };
    if building.repair.is_some() || building.max_hp - building.hp < costs::MIN_REPAIR_HEAL_HP {
        return Err(ActionError::InvalidSlot);
    }

    let missing_hp = building.max_hp - building.hp;
    let Some(heal) = costs::repair_heal_amount(missing_hp, economy.energy(), balance) else {
        return Err(ActionError::NotEnoughResources);
    };

    let energy_cost = heal * balance.economy.repair_energy_per_hp;
    if !economy.spend_energy(energy_cost) {
        return Err(ActionError::NotEnoughResources);
    }
    let duration = ((heal / building.max_hp) * balance.economy.repair_full_duration_sec).clamp(
        balance.economy.repair_min_duration_sec,
        balance.economy.repair_full_duration_sec,
    );
    building.repair = Some(RepairProgress {
        remaining_hp: heal,
        hp_per_sec: heal / duration,
    });
    Ok(())
}

/// Продвигает плавный ремонт всех чинящихся модулей базы на шаг `dt_sec`.
pub(crate) fn step_repairs(grid: &mut BaseGrid, dt_sec: f32) {
    if dt_sec <= 0.0 {
        return;
    }
    for building in grid.buildings_mut().values_mut() {
        let Some(mut progress) = building.repair else {
            continue;
        };
        let delta_hp = (progress.hp_per_sec * dt_sec).min(progress.remaining_hp);
        building.hp = (building.hp + delta_hp).min(building.max_hp);
        progress.remaining_hp -= delta_hp;

        if progress.remaining_hp <= 1e-3 || building.hp >= building.max_hp {
            // Дотягиваем `f32`-хвост вроде `99.999 / 100`, чтобы здание считалось полностью целым.
            if building.max_hp - building.hp <= 0.05 {
                building.hp = building.max_hp;
            }
            building.repair = None;
        } else {
            building.repair = Some(progress);
        }
    }
}

/// Меняет производимый тип дрона Казармы в слоте `slot`.
pub fn set_barracks_mode(
    grid: &mut BaseGrid,
    slot: SlotId,
    drone_kind: DroneKind,
    balance: &BalanceConfig,
) -> Result<(), ActionError> {
    let Some(building) = grid.buildings_mut().get_mut(&slot) else {
        return Err(ActionError::InvalidSlot);
    };
    if building.level < balance.drones.spec(drone_kind).min_barracks_level {
        return Err(ActionError::InvalidSlot);
    }
    let ModuleState::Barracks {
        drone: ref mut b_drone,
        spawn_timer_sec: ref mut timer,
    } = building.state
    else {
        return Err(ActionError::InvalidSlot);
    };
    if *b_drone != drone_kind {
        *b_drone = drone_kind;
        let interval = balance.buildings.level(BuildingKind::Barracks, building.level).spawn_interval_sec
            * balance.drones.spec(drone_kind).spawn_interval_mult;
        *timer = interval;
    }
    Ok(())
}

/// Мгновенно переключает режим Турели (`0` Автопушка, `1` Плазма Lv2+, `2` Осадная Lv3; `0` с).
pub fn set_turret_mode(
    grid: &mut BaseGrid,
    slot: SlotId,
    mode: TurretMode,
    balance: &BalanceConfig,
) -> Result<(), ActionError> {
    let Some(building) = grid.buildings_mut().get_mut(&slot) else {
        return Err(ActionError::InvalidSlot);
    };
    if building.level < balance.combat.turret_mode(mode).min_level {
        return Err(ActionError::InvalidSlot);
    }
    let ModuleState::Turret {
        mode: ref mut t_mode,
        ..
    } = building.state
    else {
        return Err(ActionError::InvalidSlot);
    };
    *t_mode = mode;
    Ok(())
}

/// Максимальный допустимый уровень модуля: `3` для Ядра, `min(hq_lvl + 1, 3)` для остальных.
fn max_allowed_level(kind: BuildingKind, hq_level: u8) -> u8 {
    match kind {
        BuildingKind::Hq => 3,
        _ => (hq_level + 1).min(3),
    }
}
