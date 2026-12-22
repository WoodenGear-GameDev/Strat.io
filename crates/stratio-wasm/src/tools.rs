//! Конечный автомат режимов взаимодействия (`InteractionMode`) и инструменты редактирования базы (`EditTool`).
//! Опирается на docs/client_and_controls.md §5 (единые клик/свайп-инструменты и умный ромб).

use stratio_core::BalanceConfig;
use stratio_core::building::{self, BaseAction, BaseGrid};
use stratio_core::economy::EconomyState;
use stratio_core::grid::{self, ALL_RHOMBUSES};
use stratio_types::{AxialCoord, BuildingKind, SlotId};

use crate::net::NetClient;

/// Внешний буфер вокруг открытых гексов базы (`+1.5` гекса): радиус гекса (`1.0`) + буфер (`1.5`).
const BASE_BUFFER_HEX_MULT: f32 = 2.5;

/// Инструмент прямого редактирования слотов своей базы (клик и непрерывная свайп-кисть).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum EditTool {
    /// Стройка выбранного вида модуля (`1–5`).
    Build(BuildingKind),
    /// Улучшение модуля на `+1` уровень (`U`).
    Upgrade,
    /// Запуск плавного ремонта повреждённого модуля (`R`).
    Repair,
    /// Добровольная продажа модуля с BFS-каскадом (`X`).
    Sell,
}

/// Единый взаимоисключающий режим взаимодействия клиента.
/// Гарантирует, что выделенное здание не может существовать одновременно с инструментом или телепортом.
#[derive(Clone, Copy, PartialEq)]
pub enum InteractionMode {
    /// Нейтральный режим: клики управляют отрядом и выделением своего модуля.
    Neutral { selected: Option<SlotId> },
    /// Активен инструмент редактирования базы (стройка/апгрейд/ремонт/продажа).
    Edit(EditTool),
    /// Прицеливание точки Гиперпрыжка (`T`).
    TeleportAim,
    /// Точка тач-телепорта зафиксирована — ждём подтверждения в `#confirm-bar`.
    /// `(x, y)` — финальная валидная точка; `(vis_x, vis_y)` — плавно сдвигаемая позиция превью.
    TeleportConfirm { x: f32, y: f32, vis_x: f32, vis_y: f32 },
}

impl EditTool {
    /// Декодирует экранный код инструмента (`0..=7`) из кнопки HUD.
    pub fn from_code(code: i8) -> Option<Self> {
        match code {
            0 => Some(Self::Build(BuildingKind::Generator)),
            1 => Some(Self::Build(BuildingKind::Turret)),
            2 => Some(Self::Build(BuildingKind::Barracks)),
            3 => Some(Self::Build(BuildingKind::Node)),
            4 => Some(Self::Build(BuildingKind::Engine)),
            5 => Some(Self::Upgrade),
            6 => Some(Self::Repair),
            7 => Some(Self::Sell),
            _ => None,
        }
    }

    /// Возвращает числовой код инструмента (`0..=7`) для подсветки активной кнопки HUD.
    pub fn to_code(self) -> i8 {
        match self {
            Self::Build(BuildingKind::Generator) => 0,
            Self::Build(BuildingKind::Turret) => 1,
            Self::Build(BuildingKind::Barracks) => 2,
            Self::Build(BuildingKind::Node) => 3,
            Self::Build(BuildingKind::Engine) => 4,
            Self::Upgrade => 5,
            Self::Repair => 6,
            Self::Sell => 7,
            Self::Build(BuildingKind::Hq) => -1,
        }
    }

    /// Переводит мировую точку в целевой слот (`Full` или `Rhombus`) своей базы.
    /// При `smart_rhombus == true` для Генератора подбирает ближайший свободный валидный ромб в гексе.
    pub fn slot_at_world(
        self,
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

        match self {
            Self::Build(kind) if kind.is_rhombus() => {
                let nearest = grid::nearest_rhombus(local_x, local_y, coord, hex_size);
                let primary = SlotId::Rhombus(coord, nearest);
                if !smart_rhombus || building::can_place(base, primary, kind) {
                    return primary;
                }
                fallback_valid_rhombus(base, coord, kind).unwrap_or(primary)
            }
            Self::Build(_) => SlotId::Full(coord),
            // В режимах Апгрейд / Ремонт / Продажа целимся в реально стоящий модуль.
            Self::Upgrade | Self::Repair | Self::Sell => {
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

    /// Проверяет, допустимо ли применить инструмент к слоту `slot` (зелёная/красная подсветка).
    pub fn can_apply(
        self,
        slot: SlotId,
        base: &BaseGrid,
        economy: &EconomyState,
        is_teleporting: bool,
        balance: &BalanceConfig,
    ) -> bool {
        let action = self.to_base_action(slot);
        building::check_base_action(base, economy, is_teleporting, action, balance)
            .is_ok_and(|preview| preview.affordable)
    }

    pub fn to_base_action(self, slot: SlotId) -> BaseAction {
        match self {
            Self::Build(kind) => BaseAction::Build(slot, kind),
            Self::Upgrade => BaseAction::Upgrade(slot),
            Self::Repair => BaseAction::Repair(slot),
            Self::Sell => BaseAction::Sell(slot),
        }
    }
}

impl InteractionMode {
    pub fn neutral() -> Self {
        Self::Neutral { selected: None }
    }

    pub fn selected_slot(self) -> Option<SlotId> {
        match self {
            Self::Neutral { selected } => selected,
            Self::Edit(_) | Self::TeleportAim | Self::TeleportConfirm { .. } => None,
        }
    }

    pub fn edit_tool(self) -> Option<EditTool> {
        match self {
            Self::Edit(tool) => Some(tool),
            Self::Neutral { .. } | Self::TeleportAim | Self::TeleportConfirm { .. } => None,
        }
    }

    pub fn active_tool_code(self) -> i8 {
        match self {
            Self::Neutral { .. } => -1,
            Self::Edit(tool) => tool.to_code(),
            Self::TeleportAim | Self::TeleportConfirm { .. } => 8,
        }
    }

    pub fn is_teleport_mode(self) -> bool {
        matches!(self, Self::TeleportAim | Self::TeleportConfirm { .. })
    }
}

/// Применяет инструмент `tool` к слоту `slot`: делает локальный предикт и ставит пакет в `net`.
pub fn apply_edit(
    tool: EditTool,
    slot: SlotId,
    base: &mut BaseGrid,
    economy: &mut EconomyState,
    is_teleporting: bool,
    net: &mut NetClient,
    balance: &stratio_core::BalanceConfig,
) -> bool {
    let action = tool.to_base_action(slot);
    if building::apply_base_action(base, economy, is_teleporting, action, balance).is_ok() {
        net.queue_base_action(action);
        true
    } else {
        false
    }
}

/// Проверяет, лежит ли мировая точка внутри зоны своей базы + буфер `+1.5` гекса.
pub fn is_inside_base_buffer(
    world_x: f32,
    world_y: f32,
    base_origin: (f32, f32),
    base: &BaseGrid,
    balance: &stratio_core::BalanceConfig,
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
