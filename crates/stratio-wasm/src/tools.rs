//! Строительные инструменты клиента (`ActiveTool`), привязка к слотам и проверка буфера `+1.5` гекса.
//! Опирается на docs/client_and_controls.md §5 (единые клик/свайп-инструменты и умный ромб).

use stratio_core::BalanceConfig;
use stratio_core::building::{self, BaseGrid, BuildingKind, SlotId};
use stratio_core::economy::{self, EconomyState};
use stratio_core::grid::{self, ALL_RHOMBUSES, AxialCoord};

use crate::input::BrushState;
use crate::net::NetClient;

/// Внешний буфер вокруг открытых гексов базы (`+1.5` гекса по docs/client_and_controls.md §5):
/// радиус самого гекса (`1.0`) + буфер (`1.5`) = `2.5 * hex_size`.
const BASE_BUFFER_HEX_MULT: f32 = 2.5;

/// Текущий активный инструмент редактирования базы.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ActiveTool {
    /// Нейтральный режим (`Esc`): подсветка скрыта, клики управляют отрядом и выделением.
    None,
    /// Стройка выбранного вида модуля (`1–5`).
    Build(BuildingKind),
    /// Улучшение модуля на `+1` уровень (`U`).
    Upgrade,
    /// Запуск плавного ремонта повреждённого модуля (`R`).
    Repair,
    /// Добровольная продажа модуля с BFS-каскадом (`X`).
    Sell,
    /// Двухшаговое прицеливание Гиперпрыжка (`T`).
    TeleportAim,
}

/// Применяет инструмент `tool` к мировой точке `(world_x, world_y)` с защитой `processed_in_stroke`.
/// В онлайн-режиме делает локальный предикт и сразу ставит сетевой пакет в очередь `net`.
#[allow(clippy::too_many_arguments)]
pub fn apply_at_world(
    tool: ActiveTool,
    world_x: f32,
    world_y: f32,
    smart_rhombus: bool,
    base_origin: (f32, f32),
    base: &mut BaseGrid,
    economy: &mut EconomyState,
    brush: &mut BrushState,
    net: &mut NetClient,
    balance: &BalanceConfig,
) -> bool {
    if tool == ActiveTool::None {
        return false;
    }

    let slot = slot_at_world(tool, world_x, world_y, smart_rhombus, base_origin, base, balance);
    if !brush.mark_processed(slot) {
        return false;
    }

    match tool {
        ActiveTool::None | ActiveTool::TeleportAim => false,
        ActiveTool::Build(kind) => {
            let ok = building::build(base, economy, slot, kind, balance);
            if ok {
                net.queue_build(slot, kind);
            }
            ok
        }
        ActiveTool::Upgrade => {
            let ok = building::upgrade(base, economy, slot, balance);
            if ok {
                net.queue_upgrade(slot);
            }
            ok
        }
        ActiveTool::Repair => {
            let ok = building::start_repair(base, economy, slot, balance);
            if ok {
                net.queue_repair(slot);
            }
            ok
        }
        ActiveTool::Sell => {
            let ok = building::sell(base, economy, slot, balance);
            if ok {
                net.queue_sell(slot);
            }
            ok
        }
    }
}

/// Проверяет, лежит ли мировая точка `(world_x, world_y)` внутри зоны своей базы + буфер `+1.5` гекса.
pub fn is_inside_base_buffer(
    world_x: f32,
    world_y: f32,
    base_origin: (f32, f32),
    base: &BaseGrid,
    balance: &BalanceConfig,
) -> bool {
    let hex_size = balance.world.hex_size;
    let max_dist = hex_size * BASE_BUFFER_HEX_MULT;
    let local_x = world_x - base_origin.0;
    let local_y = world_y - base_origin.1;

    for &coord in base.open_hexes() {
        let (cx, cy) = grid::axial_to_pixel(coord, hex_size);
        if (local_x - cx).hypot(local_y - cy) <= max_dist {
            return true;
        }
    }
    false
}

/// Проверяет, допустимо ли применить `tool` к слоту `slot` (для зелёной/красной подсветки).
pub fn can_apply(
    tool: ActiveTool,
    slot: SlotId,
    base: &BaseGrid,
    economy: &EconomyState,
    balance: &BalanceConfig,
) -> bool {
    match tool {
        ActiveTool::None | ActiveTool::TeleportAim => false,
        ActiveTool::Build(kind) => {
            let cost = economy::build_cost(base, kind, balance);
            building::can_place(base, slot, kind) && economy.can_afford(cost)
        }
        ActiveTool::Upgrade => {
            if !building::can_upgrade(base, slot) {
                return false;
            }
            let building = &base.buildings()[&slot];
            let cost = economy::upgrade_cost(building.kind, building.level + 1, balance);
            economy.can_afford(cost)
        }
        ActiveTool::Repair => base.buildings().get(&slot).is_some_and(|b| {
            b.repair.is_none() && b.hp < b.max_hp && economy.energy > 0.0
        }),
        ActiveTool::Sell => base
            .buildings()
            .get(&slot)
            .is_some_and(|b| b.kind != BuildingKind::Hq),
    }
}

/// Переводит мировую точку в целевой слот (`Full` или `Rhombus`) своей базы для `tool`.
/// При `smart_rhombus == true` для Генератора ищет ближайший свободный валидный ромб в гексе.
pub fn slot_at_world(
    tool: ActiveTool,
    world_x: f32,
    world_y: f32,
    smart_rhombus: bool,
    base_origin: (f32, f32),
    base: &BaseGrid,
    balance: &BalanceConfig,
) -> SlotId {
    let hex_size = balance.world.hex_size;
    let local_x = world_x - base_origin.0;
    let local_y = world_y - base_origin.1;
    let coord = grid::pixel_to_axial(local_x, local_y, hex_size);

    match tool {
        ActiveTool::Build(kind) if kind.is_rhombus() => {
            let nearest = grid::nearest_rhombus(local_x, local_y, coord, hex_size);
            let primary = SlotId::Rhombus(coord, nearest);
            if !smart_rhombus || building::can_place(base, primary, kind) {
                return primary;
            }
            fallback_valid_rhombus(base, coord, kind).unwrap_or(primary)
        }
        ActiveTool::Build(_) | ActiveTool::None | ActiveTool::TeleportAim => SlotId::Full(coord),
        // В режимах Апгрейд / Ремонт / Продажа целимся в реально стоящий модуль.
        ActiveTool::Upgrade | ActiveTool::Repair | ActiveTool::Sell => {
            let full_slot = SlotId::Full(coord);
            if base.has_building(full_slot) {
                return full_slot;
            }
            let rhombus = grid::nearest_rhombus(local_x, local_y, coord, hex_size);
            let rhombus_slot = SlotId::Rhombus(coord, rhombus);
            if base.has_building(rhombus_slot) {
                rhombus_slot
            } else {
                full_slot
            }
        }
    }
}

/// Ищет первый свободный валидный ромб в гексе `coord`, если ближайший ромб уже занят.
fn fallback_valid_rhombus(base: &BaseGrid, coord: AxialCoord, kind: BuildingKind) -> Option<SlotId> {
    for &sector in &ALL_RHOMBUSES {
        let slot = SlotId::Rhombus(coord, sector);
        if building::can_place(base, slot, kind) {
            return Some(slot);
        }
    }
    None
}
