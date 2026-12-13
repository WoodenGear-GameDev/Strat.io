//! Типизированные DTO-структуры (`#[wasm_bindgen]`) и упаковка данных для рендера PixiJS v8.
//! Опирается на docs/client_and_controls.md §1 (типизированный мост WASM <-> TypeScript).

use stratio_core::BalanceConfig;
use stratio_core::building::{BaseGrid, BuildingKind, SlotId};
use stratio_core::drone::{self, SquadTarget};
use stratio_core::economy::EconomyState;
use stratio_core::grid::{self, Rhombus};
use wasm_bindgen::prelude::wasm_bindgen;

use crate::camera::{Camera, CameraContext};
use crate::net::{self, NetClient};
use crate::squad::SquadState;
use crate::tools::{self, ActiveTool};

/// Сводка состояния 4 тактических кнопок и выделенной Казармы для UI.
#[wasm_bindgen]
pub struct TacticalUiState {
    pub context_is_drones: bool,
    pub drones_enabled: bool,
    pub auto_reinforce: bool,
    pub recall_enabled: bool,
    pub has_selected_barracks: bool,
    pub barracks_paused: bool,
    pub barracks_drone_kind: u8,
    pub barracks_level: u8,
    pub energy: f32,
    pub essence: f32,
    pub squad_count: u32,
    pub garrison_count: u32,
}

/// Типизированная структура параметров арены для первичной отрисовки в PixiJS.
#[wasm_bindgen]
pub struct ArenaConfig {
    pub hex_size: f32,
    pub ring1_radius: f32,
    pub ring2_radius: f32,
    pub map_radius: f32,
    pub vision_radius: f32,
    pub welzl_x: f32,
    pub welzl_y: f32,
    pub welzl_radius: f32,
}

/// Готовые параметры трансформации контейнера `world` в PixiJS (`world.position` и `world.scale`).
#[wasm_bindgen]
pub struct CameraView {
    pub offset_x: f32,
    pub offset_y: f32,
    pub zoom: f32,
}

/// Результат привязки курсора к ближайшему слоту базы для подсветки (hover).
#[wasm_bindgen]
pub struct HexSnap {
    pub q: i32,
    pub r: i32,
    pub rhombus: i8,
    pub can_place: bool,
    pub center_x: f32,
    pub center_y: f32,
}

/// Типизированное описание одного построенного модуля базы для отрисовки в PixiJS.
#[wasm_bindgen]
pub struct BuildingView {
    pub kind: u8,
    pub center_x: f32,
    pub center_y: f32,
    pub rhombus: i8,
}

/// Собирает базовую геометрию арены, радиус обзора Ядра и окружность Вельцля по `open_hexes`.
pub fn build_arena_config(
    base_origin: (f32, f32),
    base: &BaseGrid,
    vision_radius: f32,
    balance: &BalanceConfig,
) -> ArenaConfig {
    let world = &balance.world;
    let welzl = grid::open_hexes_enclosing_circle(base.open_hexes(), world.hex_size);
    ArenaConfig {
        hex_size: world.hex_size,
        ring1_radius: world.ring1_radius,
        ring2_radius: world.ring2_radius,
        map_radius: world.map_radius,
        vision_radius,
        welzl_x: base_origin.0 + welzl.x,
        welzl_y: base_origin.1 + welzl.y,
        welzl_radius: welzl.radius,
    }
}

/// Возвращает мировые центры всех открытых гексов своей базы (`[x0, y0, ...]`).
pub fn build_open_hex_centers(
    base_origin: (f32, f32),
    base: &BaseGrid,
    balance: &BalanceConfig,
) -> Vec<f32> {
    let hex_size = balance.world.hex_size;
    let open_hexes = base.open_hexes();
    let mut centers = Vec::with_capacity(open_hexes.len() * 2);
    for &coord in open_hexes {
        let (cx, cy) = grid::axial_to_pixel(coord, hex_size);
        centers.push(base_origin.0 + cx);
        centers.push(base_origin.1 + cy);
    }
    centers
}

/// Собирает все видимые модули (своей и чужих баз) для отрисовки в PixiJS.
pub fn build_buildings(
    base_origin: (f32, f32),
    base: &BaseGrid,
    net: &NetClient,
    balance: &BalanceConfig,
) -> Vec<BuildingView> {
    let hex_size = balance.world.hex_size;
    let mut list = Vec::with_capacity(base.buildings().len());

    for (&slot, building) in base.buildings() {
        let (cx, cy) = grid::axial_to_pixel(slot.coord(), hex_size);
        list.push(BuildingView {
            kind: building_kind_code(building.kind),
            center_x: base_origin.0 + cx,
            center_y: base_origin.1 + cy,
            rhombus: slot_rhombus_code(slot),
        });
    }

    for other in net.other_bases() {
        for b in &other.buildings {
            let Some(slot) = net::decode_slot(b.slot) else {
                continue;
            };
            let (cx, cy) = grid::axial_to_pixel(slot.coord(), hex_size);
            list.push(BuildingView {
                kind: building_kind_code(net::decode_kind(b.kind)),
                center_x: other.x + cx,
                center_y: other.y + cy,
                rhombus: slot_rhombus_code(slot),
            });
        }
    }

    list
}

/// Возвращает координаты 6 вершин единичного pointy-top гекса (`12` чисел).
pub fn build_unit_hex_vertices() -> Vec<f32> {
    let mut vertices = Vec::with_capacity(12);
    for i in 0..6 {
        let (vx, vy) = grid::unit_hex_vertex(i);
        vertices.push(vx);
        vertices.push(vy);
    }
    vertices
}

/// Возвращает 4 вершины одного из 3 фиксированных ромбов (`8` чисел).
pub fn build_unit_rhombus_vertices(sector: u8) -> Vec<f32> {
    let rhombus = Rhombus::from_index(sector).unwrap_or(Rhombus::Sector0);
    grid::unit_rhombus_vertices(rhombus).to_vec()
}

/// Упаковывает сдвиг и масштаб камеры для `world` в PixiJS.
pub fn build_camera_view(camera: &Camera) -> CameraView {
    let (offset_x, offset_y) = camera.world_screen_offset();
    CameraView {
        offset_x,
        offset_y,
        zoom: camera.zoom,
    }
}

/// Упаковывает всех живых дронов плоским массивом по 6 `f32`:
/// `[x, y, kind_u8, color_id, hp_ratio, is_mine (1.0/0.0)]`.
pub fn build_drones(squad: &SquadState, net: &NetClient) -> Vec<f32> {
    if net.is_online() {
        let my_id = net.my_player_id();
        let list = net.drones();
        let mut out = Vec::with_capacity(list.len() * 6);
        for d in list {
            let kind = net::decode_drone_kind(d.kind).to_u8() as f32;
            let hp_ratio = if d.max_hp > 0.0 {
                (d.hp / d.max_hp).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let is_mine = if Some(d.owner_id) == my_id { 1.0 } else { 0.0 };
            out.extend_from_slice(&[d.x, d.y, kind, d.color_id as f32, hp_ratio, is_mine]);
        }
        out
    } else {
        let mut out = Vec::with_capacity(squad.local_drones.len() * 6);
        for d in &squad.local_drones {
            let hp_ratio = if d.max_hp > 0.0 {
                (d.hp / d.max_hp).clamp(0.0, 1.0)
            } else {
                1.0
            };
            out.extend_from_slice(&[d.x, d.y, d.kind.to_u8() as f32, 0.0, hp_ratio, 1.0]);
        }
        out
    }
}

/// Возвращает точки полярной дуги от своей базы к `SquadTarget` (`[x0, y0, ...]`).
pub fn build_squad_target_arc(base_origin: (f32, f32), target: SquadTarget) -> Vec<f32> {
    match target {
        SquadTarget::None => Vec::new(),
        SquadTarget::Point { x, y } => {
            drone::sample_polar_arc(base_origin.0, base_origin.1, x, y, 24)
        }
    }
}

/// Собирает снимок состояния 4 тактических кнопок и выделенной Казармы.
pub fn build_ui_state(
    camera: &Camera,
    base: &BaseGrid,
    economy: &EconomyState,
    squad: &SquadState,
    net: &NetClient,
) -> TacticalUiState {
    let (squad_count, garrison_count) = squad.count_my_drones(net);
    let barracks = squad
        .selected_barracks
        .and_then(|slot| base.buildings().get(&slot))
        .filter(|b| b.kind == BuildingKind::Barracks);

    TacticalUiState {
        context_is_drones: camera.context() == CameraContext::Drones,
        drones_enabled: !matches!(squad.target, SquadTarget::None),
        auto_reinforce: squad.auto_reinforce,
        recall_enabled: squad_count > 0 || !matches!(squad.target, SquadTarget::None),
        has_selected_barracks: barracks.is_some(),
        barracks_paused: barracks.is_some_and(|b| b.barracks_paused),
        barracks_drone_kind: barracks.map_or(0, |b| b.barracks_drone.to_u8()),
        barracks_level: barracks.map_or(1, |b| b.level),
        energy: economy.energy,
        essence: economy.essence,
        squad_count,
        garrison_count,
    }
}

/// Пересчитывает ближайший слот под курсором для активного инструмента.
#[allow(clippy::too_many_arguments)]
pub fn build_hover_hex(
    tool: ActiveTool,
    last_cursor: Option<(f32, f32)>,
    camera: &Camera,
    base_origin: (f32, f32),
    base: &BaseGrid,
    economy: &EconomyState,
    balance: &BalanceConfig,
) -> Option<HexSnap> {
    if tool == ActiveTool::None {
        return None;
    }
    let (screen_x, screen_y) = last_cursor?;
    let (world_x, world_y) = camera.screen_to_world(screen_x, screen_y);
    let slot = tools::slot_at_world(tool, world_x, world_y, true, base_origin, base, balance);
    let coord = slot.coord();
    let (cx, cy) = grid::axial_to_pixel(coord, balance.world.hex_size);

    Some(HexSnap {
        q: coord.q,
        r: coord.r,
        rhombus: slot_rhombus_code(slot),
        can_place: tools::can_apply(tool, slot, base, economy, balance),
        center_x: base_origin.0 + cx,
        center_y: base_origin.1 + cy,
    })
}

fn slot_rhombus_code(slot: SlotId) -> i8 {
    match slot {
        SlotId::Full(_) => -1,
        SlotId::Rhombus(_, sector) => sector as i8,
    }
}

fn building_kind_code(kind: BuildingKind) -> u8 {
    match kind {
        BuildingKind::Hq => 0,
        BuildingKind::Generator => 1,
        BuildingKind::Turret => 2,
        BuildingKind::Barracks => 3,
        BuildingKind::Node => 4,
        BuildingKind::Engine => 5,
    }
}
