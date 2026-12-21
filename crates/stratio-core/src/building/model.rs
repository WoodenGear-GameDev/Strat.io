//! Модель модулей базы и хранилище занятых слотов на аксиальной сетке (`docs/architecture.md` §6).
//! В одном гексе допустимы либо один целый модуль `Full`, либо до 3 Генераторов в `Rhombus(0..=2)`.

use std::collections::{BTreeMap, BTreeSet};

use crate::arena;
use crate::config::BalanceConfig;
use crate::grid::{self, Circle};
use stratio_types::AxialCoord;
use stratio_types::{BuildingKind, DroneKind, SlotId, TurretMode};

/// Специфическое состояние активного модуля (у Ядра/Генератора/Узла/Движка — `Passive`).
#[derive(Clone, Copy)]
pub enum ModuleState {
    Passive,
    Barracks {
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
#[derive(Clone)]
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
        balance: &BalanceConfig,
    ) -> Self {
        let state = match kind {
            BuildingKind::Barracks => {
                let b_spec = balance.buildings.level(BuildingKind::Barracks, 1);
                let d_spec = balance.drones.spec(DroneKind::Raider);
                ModuleState::Barracks {
                    drone: DroneKind::Raider,
                    spawn_timer_sec: b_spec.spawn_interval_sec * d_spec.spawn_interval_mult,
                }
            }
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

    /// Возвращает производимый тип дрона Казармы, если этот модуль — Казарма.
    pub fn barracks_drone(&self) -> Option<DroneKind> {
        match self.state {
            ModuleState::Barracks { drone, .. } => Some(drone),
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
            Building::new_lv1(BuildingKind::Hq, hq_hp, 0.0, 0.0, balance),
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

    /// Тикает КД всех живых Турелей за один проход без промежуточных аллокаций и добавляет готовые в `out`.
    pub(crate) fn tick_turret_cooldowns(
        &mut self,
        dt_sec: f32,
        out: &mut Vec<(SlotId, TurretMode, u8)>,
    ) {
        for (&slot, b) in self.buildings.iter_mut() {
            if b.hp <= 0.0 {
                continue;
            }
            if let ModuleState::Turret {
                mode,
                ref mut cooldown_sec,
            } = b.state
            {
                *cooldown_sec = (*cooldown_sec - dt_sec).max(0.0);
                if *cooldown_sec <= 0.0 {
                    out.push((slot, mode, b.level));
                }
            }
        }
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
    ) -> Option<(u8, DroneKind, &mut f32)> {
        let b = self.buildings.get_mut(&slot)?;
        let level = b.level;
        match b.state {
            ModuleState::Barracks {
                drone,
                ref mut spawn_timer_sec,
            } => Some((level, drone, spawn_timer_sec)),
            _ => None,
        }
    }

    /// Пересчитывает множество открытых гексов и кэш окружности Вельцля.
    pub(super) fn rebuild_open_hexes(&mut self, balance: &BalanceConfig) {
        let nodes: Vec<AxialCoord> = self
            .buildings
            .iter()
            .filter_map(|(&slot, b)| (b.kind == BuildingKind::Node).then_some(slot.coord()))
            .collect();
        self.open_hexes = compute_open_hexes(self.hq_level(), &nodes, balance);
        self.welzl = grid::open_hexes_enclosing_circle(&self.open_hexes, balance.world.hex_size);
    }

    /// Полностью заменяет здания и руины данными из серверного снапшота.
    /// Пересобирает `open_hexes` и окружность Вельцля только если изменился уровень Ядра или набор Узлов.
    pub fn apply_snapshot(
        &mut self,
        buildings: Vec<(SlotId, Building)>,
        ruins: Vec<(SlotId, f32)>,
        balance: &BalanceConfig,
    ) {
        let prev_hq_level = self.hq_level();
        let prev_nodes: Vec<SlotId> = self
            .buildings
            .iter()
            .filter_map(|(&slot, b)| (b.kind == BuildingKind::Node).then_some(slot))
            .collect();

        self.buildings.clear();
        for (slot, building) in buildings {
            self.buildings.insert(slot, building);
        }
        self.ruins.clear();
        for (slot, remaining_sec) in ruins {
            self.ruins.insert(slot, remaining_sec);
        }

        let next_hq_level = self.hq_level();
        let next_nodes: Vec<SlotId> = self
            .buildings
            .iter()
            .filter_map(|(&slot, b)| (b.kind == BuildingKind::Node).then_some(slot))
            .collect();
        if prev_hq_level != next_hq_level || prev_nodes != next_nodes {
            self.rebuild_open_hexes(balance);
        }
    }
}

/// Вычисляет множество открытых гексов базы по уровню Ядра и координатам всех живых Узлов.
pub fn compute_open_hexes(
    hq_level: u8,
    node_coords: &[AxialCoord],
    balance: &BalanceConfig,
) -> BTreeSet<AxialCoord> {
    let mut open = BTreeSet::new();
    let center = AxialCoord { q: 0, r: 0 };
    grid::insert_hex_disk(center, arena::core_hex_radius(hq_level), &mut open);
    let node_radius = balance.buildings.node_hex_radius;
    for &coord in node_coords {
        grid::insert_hex_disk(coord, node_radius, &mut open);
    }
    open
}
