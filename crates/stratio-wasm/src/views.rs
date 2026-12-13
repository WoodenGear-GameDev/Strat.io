//! Типизированные DTO-структуры (`#[wasm_bindgen]`) и упаковка данных для PixiJS v8 (`fx`, `fog`, `minimap`).
//! Опирается на docs/client_and_controls.md §1–§4.

use stratio_core::BalanceConfig;
use stratio_core::building::{BaseGrid, BuildingKind, SlotId};
use stratio_core::drone::{self, SquadTarget};
use stratio_core::economy::EconomyState;
use stratio_core::grid::{self, Rhombus};
use stratio_core::movement;
use wasm_bindgen::prelude::wasm_bindgen;

use crate::camera::{Camera, CameraContext};
use crate::net::{self, NetClient};
use crate::squad::SquadState;
use crate::tools::{self, ActiveTool};

/// Сводка состояния 4 тактических кнопок, Казармы/Турели, телепорта и виньетки атаки.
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
    pub has_selected_turret: bool,
    pub turret_mode: u8,
    pub turret_level: u8,
    pub teleport_aim: bool,
    pub teleport_cost: f32,
    pub active_tool_code: i8,
    pub connected: bool,
    pub under_attack: bool,
    pub score: u32,
    pub energy: f32,
    pub essence: f32,
    pub squad_count: u32,
    pub garrison_count: u32,
}

#[wasm_bindgen]
pub struct ArenaConfig {
    pub hex_size: f32,
    pub ring1_radius: f32,
    pub ring2_radius: f32,
    pub map_radius: f32,
    pub welzl_x: f32,
    pub welzl_y: f32,
    pub welzl_radius: f32,
}

#[wasm_bindgen]
pub struct CameraView {
    pub offset_x: f32,
    pub offset_y: f32,
    pub zoom: f32,
}

#[wasm_bindgen]
pub struct HexSnap {
    pub q: i32,
    pub r: i32,
    pub rhombus: i8,
    pub can_place: bool,
    pub center_x: f32,
    pub center_y: f32,
}

#[wasm_bindgen]
pub struct BuildingView {
    pub kind: u8,
    pub level: u8,
    pub color_id: u8,
    pub is_mine: bool,
    pub is_selected: bool,
    pub is_ruin: bool,
    pub center_x: f32,
    pub center_y: f32,
    pub rhombus: i8,
    pub hp_ratio: f32,
}

pub fn build_arena_config(
    base_origin: (f32, f32),
    base: &BaseGrid,
    balance: &BalanceConfig,
) -> ArenaConfig {
    let world = &balance.world;
    let welzl = grid::open_hexes_enclosing_circle(base.open_hexes(), world.hex_size);
    ArenaConfig {
        hex_size: world.hex_size,
        ring1_radius: world.ring1_radius,
        ring2_radius: world.ring2_radius,
        map_radius: world.map_radius,
        welzl_x: base_origin.0 + welzl.x,
        welzl_y: base_origin.1 + welzl.y,
        welzl_radius: welzl.radius,
    }
}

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

pub fn build_buildings(
    base_origin: (f32, f32),
    base: &BaseGrid,
    selected: Option<SlotId>,
    net: &NetClient,
    balance: &BalanceConfig,
) -> Vec<BuildingView> {
    let hex_size = balance.world.hex_size;
    let my_color = net.my_color_id();
    let mut list = Vec::with_capacity(base.buildings().len() + base.ruins().len());

    for (&slot, b) in base.buildings() {
        let (cx, cy) = grid::axial_to_pixel(slot.coord(), hex_size);
        let hp_ratio = if b.max_hp > 0.0 {
            (b.hp / b.max_hp).clamp(0.0, 1.0)
        } else {
            1.0
        };
        list.push(BuildingView {
            kind: building_kind_code(b.kind),
            level: b.level,
            color_id: my_color,
            is_mine: true,
            is_selected: selected == Some(slot),
            is_ruin: false,
            center_x: base_origin.0 + cx,
            center_y: base_origin.1 + cy,
            rhombus: slot_rhombus_code(slot),
            hp_ratio,
        });
    }
    for &slot in base.ruins().keys() {
        let (cx, cy) = grid::axial_to_pixel(slot.coord(), hex_size);
        list.push(BuildingView {
            kind: 0,
            level: 1,
            color_id: my_color,
            is_mine: true,
            is_selected: false,
            is_ruin: true,
            center_x: base_origin.0 + cx,
            center_y: base_origin.1 + cy,
            rhombus: slot_rhombus_code(slot),
            hp_ratio: 1.0,
        });
    }

    for other in net.other_bases() {
        for b in &other.buildings {
            let Some(slot) = net::decode_slot(b.slot) else {
                continue;
            };
            let (cx, cy) = grid::axial_to_pixel(slot.coord(), hex_size);
            let hp_ratio = if b.max_hp > 0.0 {
                (b.hp / b.max_hp).clamp(0.0, 1.0)
            } else {
                1.0
            };
            list.push(BuildingView {
                kind: building_kind_code(net::decode_kind(b.kind)),
                level: b.level,
                color_id: other.color_id,
                is_mine: false,
                is_selected: false,
                is_ruin: false,
                center_x: other.x + cx,
                center_y: other.y + cy,
                rhombus: slot_rhombus_code(slot),
                hp_ratio,
            });
        }
        for r in &other.ruins {
            let Some(slot) = net::decode_slot(r.slot) else {
                continue;
            };
            let (cx, cy) = grid::axial_to_pixel(slot.coord(), hex_size);
            list.push(BuildingView {
                kind: 0,
                level: 1,
                color_id: other.color_id,
                is_mine: false,
                is_selected: false,
                is_ruin: true,
                center_x: other.x + cx,
                center_y: other.y + cy,
                rhombus: slot_rhombus_code(slot),
                hp_ratio: 1.0,
            });
        }
    }

    list
}

pub fn build_unit_hex_vertices() -> Vec<f32> {
    let mut vertices = Vec::with_capacity(12);
    for i in 0..6 {
        let (vx, vy) = grid::unit_hex_vertex(i);
        vertices.push(vx);
        vertices.push(vy);
    }
    vertices
}

pub fn build_unit_rhombus_vertices(sector: u8) -> Vec<f32> {
    let rhombus = Rhombus::from_index(sector).unwrap_or(Rhombus::Sector0);
    grid::unit_rhombus_vertices(rhombus).to_vec()
}

pub fn build_camera_view(camera: &Camera) -> CameraView {
    let (offset_x, offset_y) = camera.world_screen_offset();
    CameraView {
        offset_x,
        offset_y,
        zoom: camera.zoom,
    }
}

/// Упаковывает дронов плоским массивом по 7 `f32`:
/// `[x, y, kind_u8, color_id, hp_ratio, is_mine (1.0/0.0), drone_id]`.
pub fn build_drones(net: &NetClient) -> Vec<f32> {
    let my_id = net.my_player_id();
    let list = net.drones();
    let mut out = Vec::with_capacity(list.len() * 7);
    for d in list {
        let kind = net::decode_drone_kind(d.kind).to_u8() as f32;
        let hp_ratio = if d.max_hp > 0.0 {
            (d.hp / d.max_hp).clamp(0.0, 1.0)
        } else {
            1.0
        };
        let is_mine = if Some(d.owner_id) == my_id { 1.0 } else { 0.0 };
        out.extend_from_slice(&[
            d.x,
            d.y,
            kind,
            d.color_id as f32,
            hp_ratio,
            is_mine,
            d.id as f32,
        ]);
    }
    out
}

pub fn build_squad_target_arc(base_origin: (f32, f32), target: SquadTarget) -> Vec<f32> {
    match target {
        SquadTarget::None => Vec::new(),
        SquadTarget::Point { x, y }
        | SquadTarget::Entity {
            last_x: x,
            last_y: y,
            ..
        } => drone::sample_polar_arc(base_origin.0, base_origin.1, x, y, 24),
    }
}

/// Упаковывает круги обзора игрока `[x, y, r, ...]` для визуального тумана войны (`fog.ts`).
pub fn build_vision_circles_flat(
    base_origin: (f32, f32),
    base: &BaseGrid,
    squad: &SquadState,
    net: &NetClient,
    balance: &BalanceConfig,
) -> Vec<f32> {
    let circles = squad.vision_circles(base_origin, base, net, balance);
    let mut out = Vec::with_capacity(circles.len() * 3);
    for c in circles {
        out.extend_from_slice(&[c.x, c.y, c.radius]);
    }
    out
}

/// Упаковывает активные купола щитов `[x, y, shield_r, is_mine, ...]` для `fx.ts`.
pub fn build_shields_flat(
    base_origin: (f32, f32),
    net: &NetClient,
    balance: &BalanceConfig,
) -> Vec<f32> {
    let extra = balance.world.shield_push_extra_radius;
    let mut out = Vec::new();
    if net.my_has_shield() {
        out.extend_from_slice(&[base_origin.0, base_origin.1, net.my_zone_radius() + extra, 1.0]);
    }
    for other in net.other_bases() {
        if other.has_shield {
            out.extend_from_slice(&[other.x, other.y, other.zone_radius + extra, 0.0]);
        }
    }
    out
}

/// Упаковывает состояние телепорта/прицела `[from_x, from_y, to_x, to_y, progress, valid]` для `fx.ts`.
/// Возвращает пустой вектор, если телепорт не заряжается и режим `TeleportAim` не активен.
#[allow(clippy::too_many_arguments)]
pub fn build_teleport_preview_flat(
    tool: ActiveTool,
    last_cursor: Option<(f32, f32)>,
    camera: &Camera,
    base_origin: (f32, f32),
    base: &BaseGrid,
    economy: &EconomyState,
    squad: &SquadState,
    net: &NetClient,
    balance: &BalanceConfig,
) -> Vec<f32> {
    let charge_sec = balance.world.teleport_charge_sec.max(0.1);
    if let Some((tx, ty, rem)) = net.my_teleport() {
        let progress = (1.0 - rem / charge_sec).clamp(0.0, 1.0);
        return vec![base_origin.0, base_origin.1, tx, ty, progress, 1.0];
    }
    if let Some((tx, ty)) = net.pending_tp() {
        return vec![base_origin.0, base_origin.1, tx, ty, 0.05, 1.0];
    }
    if tool == ActiveTool::TeleportAim
        && let Some((sx, sy)) = last_cursor
    {
        let (wx, wy) = camera.screen_to_world(sx, sy);
        let valid = squad.can_teleport_preview(
            wx,
            wy,
            base_origin,
            base,
            economy.energy,
            net,
            balance,
        );
        return vec![
            base_origin.0,
            base_origin.1,
            wx,
            wy,
            0.0,
            if valid { 1.0 } else { 0.0 },
        ];
    }
    Vec::new()
}

/// Упаковывает данные для миникарты (`minimap.ts`) одним плоским буфером:
/// `[base_x, base_y, has_target, target_x, target_y, top_count, (x, y, color, rank)..., ping_count, (x, y, color)..., fog_count, (x, y)...]`.
pub fn build_minimap_flat(base_origin: (f32, f32), squad: &SquadState, net: &NetClient) -> Vec<f32> {
    let (has_t, tx, ty) = match squad.target {
        SquadTarget::None => (0.0, 0.0, 0.0),
        SquadTarget::Point { x, y }
        | SquadTarget::Entity {
            last_x: x,
            last_y: y,
            ..
        } => (1.0, x, y),
    };
    let leaders = net.top_leaders();
    let pings = net.intruder_pings();
    let fog = net.red_fog();

    let mut out = Vec::with_capacity(8 + leaders.len() * 4 + pings.len() * 3 + fog.len() * 2);
    out.extend_from_slice(&[base_origin.0, base_origin.1, has_t, tx, ty, leaders.len() as f32]);
    for m in leaders {
        out.extend_from_slice(&[m.x, m.y, m.color_id as f32, m.rank as f32]);
    }
    out.push(pings.len() as f32);
    for p in pings {
        out.extend_from_slice(&[p.x, p.y, p.color_id as f32]);
    }
    out.push(fog.len() as f32);
    for f in fog {
        out.extend_from_slice(&[f.x, f.y]);
    }
    out
}

#[allow(clippy::too_many_arguments)]
pub fn build_ui_state(
    tool: ActiveTool,
    last_cursor: Option<(f32, f32)>,
    camera: &Camera,
    base_origin: (f32, f32),
    base: &BaseGrid,
    economy: &EconomyState,
    squad: &SquadState,
    net: &NetClient,
    balance: &BalanceConfig,
) -> TacticalUiState {
    let (squad_count, garrison_count) = squad.count_my_drones(net);
    let selected = squad
        .selected_building
        .and_then(|slot| base.buildings().get(&slot));
    let barracks = selected.filter(|b| b.kind == BuildingKind::Barracks);
    let turret = selected.filter(|b| b.kind == BuildingKind::Turret);

    let teleport_cost = if tool == ActiveTool::TeleportAim
        && let Some((sx, sy)) = last_cursor
    {
        let (wx, wy) = camera.screen_to_world(sx, sy);
        movement::teleport_cost(base, base_origin.0, base_origin.1, wx, wy, balance)
    } else {
        0.0
    };

    TacticalUiState {
        context_is_drones: camera.context() == CameraContext::Drones,
        drones_enabled: !matches!(squad.target, SquadTarget::None),
        auto_reinforce: squad.auto_reinforce,
        recall_enabled: squad_count > 0 || !matches!(squad.target, SquadTarget::None),
        has_selected_barracks: barracks.is_some(),
        barracks_paused: barracks.is_some_and(|b| b.barracks_paused),
        barracks_drone_kind: barracks.map_or(0, |b| b.barracks_drone.to_u8()),
        barracks_level: barracks.map_or(1, |b| b.level),
        has_selected_turret: turret.is_some(),
        turret_mode: turret.map_or(0, |b| b.turret_mode),
        turret_level: turret.map_or(1, |b| b.level),
        teleport_aim: tool == ActiveTool::TeleportAim,
        teleport_cost,
        active_tool_code: active_tool_code(tool),
        connected: net.is_connected(),
        under_attack: net.under_attack(),
        score: net.score(),
        energy: economy.energy,
        essence: economy.essence,
        squad_count,
        garrison_count,
    }
}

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
    if tool == ActiveTool::None || tool == ActiveTool::TeleportAim {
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

fn active_tool_code(tool: ActiveTool) -> i8 {
    match tool {
        ActiveTool::None => -1,
        ActiveTool::Build(BuildingKind::Generator) => 0,
        ActiveTool::Build(BuildingKind::Turret) => 1,
        ActiveTool::Build(BuildingKind::Barracks) => 2,
        ActiveTool::Build(BuildingKind::Node) => 3,
        ActiveTool::Build(BuildingKind::Engine) => 4,
        ActiveTool::Upgrade => 5,
        ActiveTool::Repair => 6,
        ActiveTool::Sell => 7,
        ActiveTool::TeleportAim => 8,
        ActiveTool::Build(BuildingKind::Hq) => -1,
    }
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
