//! Экономика базы: пассивный доход, лимит, оверкап, стройка, апгрейд, ремонт и продажа.
//!
//! Все формулы берут числа строго из `&BalanceConfig` и защищены `debug_assert!`.

use stratio_protocol::{BalanceConfig, BuildingKind, SlotAddr};

use crate::{
    grid,
    state::{Building, PlayerBase},
};

/// Считает суммарную ёмкость хранилища Энергии (`energy_cap`) по всем зданиям базы.
pub fn compute_energy_cap(buildings: &[Building], cfg: &BalanceConfig) -> f32 {
    let mut cap = 0.0_f32;
    for b in buildings {
        cap += match b.kind {
            BuildingKind::Core => cfg.core.energy_cap,
            BuildingKind::Generator => cfg
                .generator_level(b.level)
                .map_or(0.0, |lvl| lvl.energy_cap),
            BuildingKind::Turret => 0.0,
        };
    }
    debug_assert!(cap.is_finite() && cap >= 0.0);
    cap
}

/// Считает суммарный пассивный доход Энергии в секунду по всем зданиям базы.
pub fn compute_income_per_sec(buildings: &[Building], cfg: &BalanceConfig) -> f32 {
    let mut income = 0.0_f32;
    for b in buildings {
        income += match b.kind {
            BuildingKind::Core => cfg.core.income_per_sec,
            BuildingKind::Generator => cfg
                .generator_level(b.level)
                .map_or(0.0, |lvl| lvl.income_per_sec),
            BuildingKind::Turret => 0.0,
        };
    }
    debug_assert!(income.is_finite() && income >= 0.0);
    income
}

/// Возвращает максимальное здоровье здания указанного типа и уровня из `BalanceConfig`.
pub const fn building_max_hp(kind: BuildingKind, level: u8, cfg: &BalanceConfig) -> Option<f32> {
    match kind {
        BuildingKind::Core => {
            if level == 1 {
                Some(cfg.core.hp)
            } else {
                None
            }
        }
        BuildingKind::Generator => match cfg.generator_level(level) {
            Some(lvl) => Some(lvl.hp),
            None => None,
        },
        BuildingKind::Turret => match cfg.turret_level(level) {
            Some(lvl) => Some(lvl.hp),
            None => None,
        },
    }
}

/// Возвращает цену постройки нового здания `kind` Ур. 1 (или `None`, если строить нельзя).
pub const fn build_cost(kind: BuildingKind, cfg: &BalanceConfig) -> Option<f32> {
    match kind {
        BuildingKind::Core => None,
        BuildingKind::Generator => Some(cfg.generator_levels[0].cost),
        BuildingKind::Turret => Some(cfg.turret_levels[0].cost),
    }
}

/// Возвращает цену апгрейда существующего здания до следующего уровня (Ур. 1 → Ур. 2).
pub const fn upgrade_cost(building: &Building, cfg: &BalanceConfig) -> Option<f32> {
    match (building.kind, building.level) {
        (BuildingKind::Generator, 1) => Some(cfg.generator_levels[1].cost),
        (BuildingKind::Turret, 1) => Some(cfg.turret_levels[1].cost),
        _ => None,
    }
}

/// Суммарная Энергия, вложенная в здание (постройка Ур. 1 + апгрейды до текущего уровня).
/// Используется и для расчёта возврата при продаже, и для награды убийце за снос модуля.
pub const fn invested_cost(kind: BuildingKind, level: u8, cfg: &BalanceConfig) -> f32 {
    match (kind, level) {
        (BuildingKind::Generator, 1) => cfg.generator_levels[0].cost,
        (BuildingKind::Generator, 2) => {
            cfg.generator_levels[0].cost + cfg.generator_levels[1].cost
        }
        (BuildingKind::Turret, 1) => cfg.turret_levels[0].cost,
        (BuildingKind::Turret, 2) => cfg.turret_levels[0].cost + cfg.turret_levels[1].cost,
        _ => 0.0,
    }
}

/// Считает возврат Энергии при продаже здания с учётом его вложенной стоимости
/// и текущей доли оставшегося HP (`hp / max_hp`).
pub fn sell_refund(building: &Building, cfg: &BalanceConfig) -> f32 {
    let invested = invested_cost(building.kind, building.level, cfg);

    if invested <= 0.0 || building.max_hp <= 0.0 {
        return 0.0;
    }

    let hp_ratio = (building.hp / building.max_hp).clamp(0.0, 1.0);
    let refund = invested * cfg.sell_refund_ratio * hp_ratio;
    debug_assert!(refund.is_finite() && refund >= 0.0);
    refund
}

/// Пытается построить здание `kind` в слоте `addr`.
///
/// Возвращает `true`, если геометрия валидна и хватило Энергии.
pub fn try_build(
    base: &mut PlayerBase,
    kind: BuildingKind,
    addr: SlotAddr,
    cfg: &BalanceConfig,
) -> bool {
    if grid::check_placement(&base.buildings, kind, addr, cfg).is_err() {
        return false;
    }

    let Some(cost) = build_cost(kind, cfg) else {
        return false;
    };
    let Some(max_hp) = building_max_hp(kind, 1, cfg) else {
        return false;
    };

    if base.energy < cost {
        return false;
    }

    base.energy = (base.energy - cost).max(0.0);
    base.buildings.push(Building {
        addr,
        kind,
        level: 1,
        hp: max_hp,
        max_hp,
        repairing: false,
        cooldown_left: 0.0,
    });
    base.bump_layout_version();

    debug_assert!(base.energy.is_finite() && base.energy >= 0.0);
    true
}

/// Пытается улучшить здание в слоте `addr` на 1 уровень (Генератор Ур. 1 → Ур. 2).
///
/// При апгрейде к текущему `hp` прибавляется прирост `max_hp`, поэтому целое здание
/// остаётся целым, а повреждённое не теряет набранное здоровье.
pub fn try_upgrade(base: &mut PlayerBase, addr: SlotAddr, cfg: &BalanceConfig) -> bool {
    let Some(building) = base.find_building(addr) else {
        return false;
    };
    let Some(cost) = upgrade_cost(building, cfg) else {
        return false;
    };
    let next_level = building.level.saturating_add(1);
    let Some(next_max_hp) = building_max_hp(building.kind, next_level, cfg) else {
        return false;
    };

    if base.energy < cost {
        return false;
    }

    base.energy = (base.energy - cost).max(0.0);
    if let Some(b) = base.find_building_mut(addr) {
        let hp_bonus = (next_max_hp - b.max_hp).max(0.0);
        b.level = next_level;
        b.max_hp = next_max_hp;
        b.hp = (b.hp + hp_bonus).min(b.max_hp);
        if b.hp >= b.max_hp {
            b.repairing = false;
        }
    }
    base.bump_layout_version();

    debug_assert!(base.energy.is_finite() && base.energy >= 0.0);
    true
}

/// Включает или ставит на паузу постепенный ремонт здания в слоте `addr`.
///
/// Целое здание (`hp >= max_hp`) нельзя поставить на ремонт.
pub fn try_toggle_repair(base: &mut PlayerBase, addr: SlotAddr) -> bool {
    let Some(b) = base.find_building_mut(addr) else {
        return false;
    };

    if b.repairing {
        b.repairing = false;
        return true;
    }

    if b.hp < b.max_hp {
        b.repairing = true;
        return true;
    }

    false
}

/// Пытается продать (снести) здание в слоте `addr`.
///
/// Ядро продать нельзя. Возвращённая Энергия НЕ обрезается по новому (сниженному)
/// `energy_cap`, поэтому продажа при полном складе естественно переводит игрока
/// в состояние оверкапа с паузой пассивного дохода.
pub fn try_sell(base: &mut PlayerBase, addr: SlotAddr, cfg: &BalanceConfig) -> bool {
    let Some(idx) = base.buildings.iter().position(|b| b.addr == addr) else {
        return false;
    };

    let building = base.buildings[idx];
    if building.kind == BuildingKind::Core {
        return false;
    }

    let refund = sell_refund(&building, cfg);
    base.buildings.remove(idx);
    base.energy += refund;
    base.bump_layout_version();

    debug_assert!(base.energy.is_finite() && base.energy >= 0.0);
    true
}

/// Выполняет один экономический шаг базы за интервал `dt` (обычно `0.05` с при `20 Гц`):
/// 1. Начисляет пассивный доход до `energy_cap` (при оверкапе `energy >= cap` доход на паузе).
/// 2. Постепенно чинит здания с флагом `repairing == true`, списывая Энергию пропорционально HP.
pub fn tick_economy(base: &mut PlayerBase, dt: f32, cfg: &BalanceConfig) {
    debug_assert!(dt.is_finite() && dt >= 0.0);

    // 1. Пассивный доход с паузой при оверкапе.
    let cap = compute_energy_cap(&base.buildings, cfg);
    if base.energy < cap {
        let income = compute_income_per_sec(&base.buildings, cfg);
        base.energy = (base.energy + income * dt).min(cap);
    }

    // 2. Постепенный ремонт всех зданий, поставленных на починку.
    let full_dur = cfg.repair_full_duration_sec.max(0.001);
    let energy_per_hp = cfg.repair_energy_per_hp.max(0.0);

    for b in &mut base.buildings {
        if !b.repairing {
            continue;
        }
        if b.hp >= b.max_hp {
            b.hp = b.max_hp;
            b.repairing = false;
            continue;
        }

        let hp_per_sec = b.max_hp / full_dur;
        let missing_hp = b.max_hp - b.hp;
        let want_hp = (hp_per_sec * dt).min(missing_hp);

        let actual_hp = if energy_per_hp <= 0.0 {
            want_hp
        } else if base.energy <= 0.0 {
            0.0
        } else {
            let max_affordable_hp = base.energy / energy_per_hp;
            want_hp.min(max_affordable_hp)
        };

        if actual_hp > 0.0 {
            let spent = actual_hp * energy_per_hp;
            base.energy = (base.energy - spent).max(0.0);
            b.hp = (b.hp + actual_hp).min(b.max_hp);
        }

        if b.hp >= b.max_hp - 1e-4 {
            b.hp = b.max_hp;
            b.repairing = false;
        }

        debug_assert!(b.hp.is_finite() && b.hp >= 0.0 && b.hp <= b.max_hp);
    }

    debug_assert!(base.energy.is_finite() && base.energy >= 0.0);
}
