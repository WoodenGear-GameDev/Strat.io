//! Модель модулей базы и хранилище занятых слотов на аксиальной сетке (`docs/architecture.md` §6).
//! В одном гексе допустимы либо один целый модуль `Full`, либо до 3 Генераторов в `Rhombus(0..=2)`.

use std::collections::{BTreeMap, BTreeSet};

use crate::arena;
use crate::config::BalanceConfig;
use crate::grid::{self, AxialCoord, Circle};
use crate::types::{BuildingKind, DroneKind, SlotId, TurretMode};

/// Специфическое состояние активного модуля (у Ядра/Генератора/Узла/Движка — `Passive`).
#[derive(Clone, Copy)]
pub enum ModuleState {
    Passive,
    Barracks {
        paused: bool,
        drone: DroneKind,
        spawn_timer_sec: f32,
    },
    Turret {
        mode: TurretMode,
        cooldown_sec: f32,
    },
}

/// Состояние активного плавного ремонта одного модуля.
#[derive(Clone, Copy)]
pub struct RepairProgress {
    pub remaining_hp: f32,
    pub hp_per_sec: f32,
}

/// Один живой модуль базы со здоровьем, уровнем, вложенными ресурсами и состоянием.
#[derive(Clone, Copy)]
pub struct Building {
    pub kind: BuildingKind,
    pub level: u8,
    pub hp: f32,
    pub max_hp: f32,
    pub energy_invested: f32,
    pub essence_invested: f32,
    pub repair: Option<RepairProgress>,
    pub state: ModuleState,
}

/// Сетка одной базы: открытые гексы, кэш окружности Вельцля, живые модули и временные руины.
/// Используем `BTreeSet`/`BTreeMap` для строго детерминированного порядка обхода.
pub struct BaseGrid {
    open_hexes: BTreeSet<AxialCoord>,
    /// Кэшированная окружность Вельцля по `open_hexes` (пересчитывается только при изменении сетки).
    welzl: Circle,
    buildings: BTreeMap<SlotId, Building>,
    ruins: BTreeMap<SlotId, f32>,
}

impl Building {
    /// Создаёт новый модуль 1-го уровня с корректным начальным `ModuleState`.
    pub(super) fn new_lv1(
        kind: BuildingKind,
        hp: f32,
        energy_invested: f32,
        essence_invested: f32,
    ) -> Self {
        let state = match kind {
            BuildingKind::Barracks => ModuleState::Barracks {
                paused: false,
                drone: DroneKind::Raider,
                spawn_timer_sec: 0.0,
            },
            BuildingKind::Turret => ModuleState::Turret {
                mode: TurretMode::Autocannon,
                cooldown_sec: 0.0,
            },
            _ => ModuleState::Passive,
        };
        Self {
            kind,
            level: 1,
            hp,
            max_hp: hp,
            energy_invested,
            essence_invested,
            repair: None,
            state,
        }
    }

    /// Возвращает настройки Казармы `(paused, drone)`, если этот модуль — Казарма.
    pub fn barracks_info(&self) -> Option<(bool, DroneKind)> {
        match self.state {
            ModuleState::Barracks { paused, drone, .. } => Some((paused, drone)),
            _ => None,
        }
    }

    /// Возвращает режим Турели, если этот модуль — Турель.
    pub fn turret_mode(&self) -> Option<TurretMode> {
        match self.state {
            ModuleState::Turret { mode, .. } => Some(mode),
            _ => None,
        }
    }
}

impl BaseGrid {
    /// Создаёт стартовую базу с Ядром Lv1 в `(0, 0)` и открытым диском из 7 гексов.
    pub fn new(balance: &BalanceConfig) -> Self {
        let center = AxialCoord { q: 0, r: 0 };
        let hq_hp = balance.buildings.level(BuildingKind::Hq, 1).hp;

        let mut buildings = BTreeMap::new();
        buildings.insert(
            SlotId::Full(center),
            Building::new_lv1(BuildingKind::Hq, hq_hp, 0.0, 0.0),
        );

        let mut grid_data = Self {
            open_hexes: BTreeSet::new(),
            welzl: Circle {
                x: 0.0,
                y: 0.0,
                radius: 0.0,
            },
            buildings,
            ruins: BTreeMap::new(),
        };
        grid_data.rebuild_open_hexes(balance);
        grid_data
    }

    pub fn open_hexes(&self) -> &BTreeSet<AxialCoord> {
        &self.open_hexes
    }

    /// Возвращает кэшированную окружность Вельцля для `open_hexes` в локальных координатах базы.
    pub fn welzl(&self) -> Circle {
        self.welzl
    }

    pub fn buildings(&self) -> &BTreeMap<SlotId, Building> {
        &self.buildings
    }

    pub(super) fn buildings_mut(&mut self) -> &mut BTreeMap<SlotId, Building> {
        &mut self.buildings
    }

    pub fn ruins(&self) -> &BTreeMap<SlotId, f32> {
        &self.ruins
    }

    pub(super) fn ruins_mut(&mut self) -> &mut BTreeMap<SlotId, f32> {
        &mut self.ruins
    }

    pub fn has_building(&self, slot: SlotId) -> bool {
        self.buildings.contains_key(&slot)
    }

    pub fn has_ruin(&self, slot: SlotId) -> bool {
        self.ruins.contains_key(&slot)
    }

    pub fn hq_level(&self) -> u8 {
        let hq_slot = SlotId::Full(AxialCoord { q: 0, r: 0 });
        self.buildings.get(&hq_slot).map_or(1, |hq| hq.level)
    }

    pub fn count_kind(&self, kind: BuildingKind) -> usize {
        self.buildings.values().filter(|b| b.kind == kind).count()
    }

    /// Наносит урон `raw_damage` модулю в `slot`; возвращает `(фактический урон, это Ядро)`.
    pub(crate) fn apply_damage(&mut self, slot: SlotId, raw_damage: f32) -> (f32, bool) {
        let Some(b) = self.buildings.get_mut(&slot) else {
            return (0.0, false);
        };
        let applied = raw_damage.max(0.0).min(b.hp.max(0.0));
        b.hp = (b.hp - applied).max(0.0);
        (applied, b.kind == BuildingKind::Hq)
    }

    /// Уменьшает КД Турели в `slot` на `dt_sec`; при готовности возвращает `Some((mode, level))`.
    pub(crate) fn tick_turret_cooldown(
        &mut self,
        slot: SlotId,
        dt_sec: f32,
    ) -> Option<(TurretMode, u8)> {
        let b = self.buildings.get_mut(&slot)?;
        if b.hp <= 0.0 {
            return None;
        }
        if let ModuleState::Turret {
            mode,
            ref mut cooldown_sec,
        } = b.state
        {
            *cooldown_sec = (*cooldown_sec - dt_sec).max(0.0);
            if *cooldown_sec <= 0.0 {
                return Some((mode, b.level));
            }
        }
        None
    }

    /// Устанавливает оставшийся КД выстрела Турели в `slot`.
    pub(crate) fn set_turret_cooldown(&mut self, slot: SlotId, cooldown: f32) {
        if let Some(b) = self.buildings.get_mut(&slot)
            && let ModuleState::Turret {
                ref mut cooldown_sec,
                ..
            } = b.state
        {
            *cooldown_sec = cooldown.max(0.0);
        }
    }

    /// Возвращает мутабельный доступ только к таймеру спавна Казармы (без права менять `kind`/`level`).
    pub(crate) fn barracks_spawn_timer_mut(
        &mut self,
        slot: SlotId,
    ) -> Option<(u8, bool, DroneKind, &mut f32)> {
        let b = self.buildings.get_mut(&slot)?;
        let level = b.level;
        match b.state {
            ModuleState::Barracks {
                paused,
                drone,
                ref mut spawn_timer_sec,
            } => Some((level, paused, drone, spawn_timer_sec)),
            _ => None,
        }
    }

    /// Пересчитывает множество открытых гексов и кэш окружности Вельцля.
    pub(super) fn rebuild_open_hexes(&mut self, balance: &BalanceConfig) {
        self.open_hexes.clear();
        let center = AxialCoord { q: 0, r: 0 };
        grid::insert_hex_disk(center, arena::core_hex_radius(self.hq_level()), &mut self.open_hexes);

        let node_radius = balance.buildings.node_hex_radius;
        for (&slot, building) in &self.buildings {
            if building.kind == BuildingKind::Node {
                grid::insert_hex_disk(slot.coord(), node_radius, &mut self.open_hexes);
            }
        }
        self.welzl = grid::open_hexes_enclosing_circle(&self.open_hexes, balance.world.hex_size);
    }

    /// Полностью заменяет здания и руины данными из серверного снапшота и обновляет `open_hexes`.
    pub fn apply_snapshot(
        &mut self,
        buildings: Vec<(SlotId, Building)>,
        ruins: Vec<(SlotId, f32)>,
        balance: &BalanceConfig,
    ) {
        self.buildings.clear();
        for (slot, building) in buildings {
            self.buildings.insert(slot, building);
        }
        self.ruins.clear();
        for (slot, remaining_sec) in ruins {
            self.ruins.insert(slot, remaining_sec);
        }
        self.rebuild_open_hexes(balance);
    }
}
