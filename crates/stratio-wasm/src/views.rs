//! Сериализуемые DTO-структуры (`serde` + `serde-wasm-bindgen`) и упаковка геометрии для PixiJS v8.
//! Напрямую переиспользует `Serialize`-типы `stratio-protocol` (без лишних обёрток и `.free()`).

use serde::Serialize;
use stratio_core::building::{BuildingKind, SlotId};
use stratio_core::drone;
use stratio_core::grid::{self, Rhombus};
use stratio_core::movement;
use stratio_protocol::{HitscanShot, IntruderPing, MeleeHit, RedFogMarker, TopLeaderMarker};

use crate::net::{self, NetSession, TeleportState};
use crate::tactics::{self, ClientState};
use crate::tools::InteractionMode;

#[derive(Serialize)]
pub struct ArenaConfig {
    pub hex_size: f32,
    pub ring1_radius: f32,
    pub ring2_radius: f32,
    pub map_radius: f32,
    pub welzl_x: f32,
    pub welzl_y: f32,
    pub welzl_radius: f32,
}

#[derive(Serialize)]
pub struct CameraView {
    pub offset_x: f32,
    pub offset_y: f32,
    pub zoom: f32,
}

#[derive(Serialize)]
pub struct HoverSnap {
    pub rhombus: i8,
    pub can_place: bool,
    pub center_x: f32,
    pub center_y: f32,
}

#[derive(Serialize)]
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

#[derive(Serialize)]
pub struct DroneView {
    pub id: u32,
    pub x: f32,
    pub y: f32,
    pub kind: u8,
    pub color_id: u8,
    pub hp_ratio: f32,
    pub is_mine: bool,
}

#[derive(Serialize)]
pub struct ShieldView {
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    pub is_mine: bool,
}

#[derive(Serialize)]
pub struct TeleportView {
    pub from_x: f32,
    pub from_y: f32,
    pub to_x: f32,
    pub to_y: f32,
    pub progress: f32,
    pub valid: bool,
}

/// Единый пакет данных одного кадра рендера (`stage.ts` получает всё за 1 вызов WASM).
#[derive(Serialize)]
pub struct FrameView {
    pub bases_moved: bool,
    pub camera: CameraView,
    pub hover: Option<HoverSnap>,
    pub drones: Vec<DroneView>,
    pub shields: Vec<ShieldView>,
    pub teleport: Option<TeleportView>,
    pub hitscan_shots: Vec<HitscanShot>,
    pub melee_hits: Vec<MeleeHit>,
}

#[derive(Serialize)]
pub struct MinimapView<'a> {
    pub base_x: f32,
    pub base_y: f32,
    pub target: Option<(f32, f32)>,
    pub top_leaders: &'a [TopLeaderMarker],
    pub intruder_pings: &'a [IntruderPing],
    pub red_fog: &'a [RedFogMarker],
}

/// Полная сводка состояния HUD (читается в `main.ts` одним вызовом раз в 120 мс).
#[derive(Serialize)]
pub struct UiState {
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
    pub under_attack: bool,
    pub score: u32,
    pub energy: f32,
    pub essence: f32,
    pub squad_count: u32,
    pub garrison_count: u32,
    pub leaderboard_text: String,
    pub game_over_text: Option<String>,
}

pub fn arena_config(s: &ClientState) -> ArenaConfig {
    let w = &s.balance.world;
    let origin = s.my_render_origin();
    let welzl = s.base.welzl();
    ArenaConfig {
        hex_size: w.hex_size,
        ring1_radius: w.ring1_radius,
        ring2_radius: w.ring2_radius,
        map_radius: w.map_radius,
        welzl_x: origin.0 + welzl.x,
        welzl_y: origin.1 + welzl.y,
        welzl_radius: welzl.radius,
    }
}

pub fn frame_view(s: &mut ClientState, bases_moved: bool) -> FrameView {
    let (offset_x, offset_y) = s.camera.world_screen_offset();
    let my_id = s.net.my_player_id();
    let drones = s
        .net
        .data
        .drones
        .iter()
        .map(|d| {
            let (x, y) = s.smoother.drone_pos(d.id, (d.x, d.y));
            DroneView {
                id: d.id,
                x,
                y,
                kind: d.kind.to_u8(),
                color_id: d.color_id,
                hp_ratio: hp_ratio(d.hp, d.max_hp),
                is_mine: Some(d.owner_id) == my_id,
            }
        })
        .collect();

    FrameView {
        bases_moved,
        camera: CameraView { offset_x, offset_y, zoom: s.camera.zoom },
        hover: build_hover(s),
        drones,
        shields: build_shields(s),
        teleport: build_teleport(s),
        hitscan_shots: std::mem::take(&mut s.net.data.hitscan_shots),
        melee_hits: std::mem::take(&mut s.net.data.melee_hits),
    }
}

pub fn buildings(s: &ClientState) -> Vec<BuildingView> {
    let hex_size = s.balance.world.hex_size;
    let origin = s.my_render_origin();
    let selected = s.mode.selected_slot();
    let my_color = s.net.data.my_color_id;
    let mut list = Vec::with_capacity(s.base.buildings().len() + s.base.ruins().len());

    for (&slot, b) in s.base.buildings() {
        list.push(building_view(
            origin,
            slot,
            hex_size,
            b.kind.to_u8(),
            b.level,
            (my_color, true, selected == Some(slot)),
            hp_ratio(b.hp, b.max_hp),
        ));
    }
    for &slot in s.base.ruins().keys() {
        list.push(ruin_view(origin, slot, hex_size, my_color, true));
    }

    for other in &s.net.data.other_bases {
        let o_origin = s.smoother.base_pos(other.player_id, (other.x, other.y));
        for b in &other.buildings {
            if let Some(slot) = net::decode_slot(b.slot) {
                list.push(building_view(
                    o_origin,
                    slot,
                    hex_size,
                    b.kind.to_u8(),
                    b.level,
                    (other.color_id, false, false),
                    hp_ratio(b.hp, b.max_hp),
                ));
            }
        }
        for r in &other.ruins {
            if let Some(slot) = net::decode_slot(r.slot) {
                list.push(ruin_view(o_origin, slot, hex_size, other.color_id, false));
            }
        }
    }
    list
}

pub fn minimap(s: &ClientState) -> MinimapView<'_> {
    let origin = s.my_render_origin();
    MinimapView {
        base_x: origin.0,
        base_y: origin.1,
        target: s.squad_target,
        top_leaders: &s.net.data.top_leaders,
        intruder_pings: &s.net.data.intruder_pings,
        red_fog: &s.net.data.red_fog,
    }
}

pub fn ui_state(s: &ClientState) -> UiState {
    let (squad_count, garrison_count) = tactics::count_my_drones(s);
    let selected = s.mode.selected_slot().and_then(|slot| s.base.buildings().get(&slot));
    let barracks = selected.filter(|b| b.kind == BuildingKind::Barracks);
    let turret = selected.filter(|b| b.kind == BuildingKind::Turret);

    let teleport_cost = if s.mode == InteractionMode::TeleportAim
        && let Some((sx, sy)) = s.last_cursor
    {
        let (wx, wy) = s.camera.screen_to_world(sx, sy);
        movement::teleport_cost(&s.base, s.base_origin.0, s.base_origin.1, wx, wy, &s.balance)
    } else {
        0.0
    };

    let leaderboard_text = s
        .net
        .data
        .leaderboard
        .iter()
        .enumerate()
        .map(|(i, e)| format!("{}. {} — {} ({} убийств)", i + 1, e.nickname, e.score, e.kills))
        .collect::<Vec<_>>()
        .join("\n");

    let game_over_text = match &s.net.session {
        NetSession::GameOver(text) => Some(text.clone()),
        _ => None,
    };

    UiState {
        context_is_drones: s.camera.is_drones(),
        drones_enabled: s.squad_target.is_some(),
        auto_reinforce: s.auto_reinforce,
        recall_enabled: squad_count > 0 || s.squad_target.is_some(),
        has_selected_barracks: barracks.is_some(),
        barracks_paused: barracks.and_then(|b| b.barracks_info()).is_some_and(|(p, _)| p),
        barracks_drone_kind: barracks.and_then(|b| b.barracks_info()).map_or(0, |(_, d)| d.to_u8()),
        barracks_level: barracks.map_or(1, |b| b.level),
        has_selected_turret: turret.is_some(),
        turret_mode: turret.and_then(|b| b.turret_mode()).map_or(0, |m| m.to_u8()),
        turret_level: turret.map_or(1, |b| b.level),
        teleport_aim: s.mode == InteractionMode::TeleportAim,
        teleport_cost,
        active_tool_code: s.mode.active_tool_code(),
        under_attack: s.net.data.under_attack,
        score: s.net.data.score,
        energy: s.economy.energy,
        essence: s.economy.essence,
        squad_count,
        garrison_count,
        leaderboard_text,
        game_over_text,
    }
}

pub fn open_hex_centers(s: &ClientState) -> Vec<f32> {
    let hex_size = s.balance.world.hex_size;
    let origin = s.my_render_origin();
    let mut out = Vec::with_capacity(s.base.open_hexes().len() * 2);
    for &coord in s.base.open_hexes() {
        let (cx, cy) = grid::axial_to_pixel(coord, hex_size);
        out.extend_from_slice(&[origin.0 + cx, origin.1 + cy]);
    }
    out
}

pub fn unit_hex_vertices() -> Vec<f32> {
    let mut out = Vec::with_capacity(12);
    for i in 0..6 {
        let (vx, vy) = grid::unit_hex_vertex(i);
        out.extend_from_slice(&[vx, vy]);
    }
    out
}

pub fn unit_rhombus_vertices(sector: u8) -> Vec<f32> {
    grid::unit_rhombus_vertices(Rhombus::from_index(sector).unwrap_or(Rhombus::Sector0)).to_vec()
}

pub fn squad_target_arc(s: &ClientState) -> Vec<f32> {
    match s.squad_target {
        None => Vec::new(),
        Some((tx, ty)) => {
            let origin = s.my_render_origin();
            drone::sample_polar_arc(origin.0, origin.1, tx, ty, 24)
        }
    }
}

pub fn vision_circles_flat(s: &ClientState) -> Vec<f32> {
    let mut out = Vec::with_capacity(s.vision_cache.len() * 3);
    for c in &s.vision_cache {
        out.extend_from_slice(&[c.x, c.y, c.radius]);
    }
    out
}

fn build_hover(s: &ClientState) -> Option<HoverSnap> {
    let tool = s.mode.edit_tool()?;
    let (sx, sy) = s.last_cursor?;
    let (wx, wy) = s.camera.screen_to_world(sx, sy);
    let origin = s.my_render_origin();
    let slot = tool.slot_at_world(wx, wy, true, origin, &s.base, &s.balance);
    let (cx, cy) = grid::axial_to_pixel(slot.coord(), s.balance.world.hex_size);
    Some(HoverSnap {
        rhombus: slot_rhombus_code(slot),
        can_place: tool.can_apply(slot, &s.base, &s.economy, &s.balance),
        center_x: origin.0 + cx,
        center_y: origin.1 + cy,
    })
}

fn build_shields(s: &ClientState) -> Vec<ShieldView> {
    let extra = s.balance.world.shield_push_extra_radius;
    let mut out = Vec::new();
    if s.net.data.my_has_shield {
        let origin = s.my_render_origin();
        out.push(ShieldView { x: origin.0, y: origin.1, radius: s.net.data.my_zone_radius + extra, is_mine: true });
    }
    for other in &s.net.data.other_bases {
        if other.shield.is_some() {
            let origin = s.smoother.base_pos(other.player_id, (other.x, other.y));
            out.push(ShieldView { x: origin.0, y: origin.1, radius: other.zone_radius + extra, is_mine: false });
        }
    }
    out
}

fn build_teleport(s: &ClientState) -> Option<TeleportView> {
    let origin = s.my_render_origin();
    let charge_sec = s.balance.world.teleport_charge_sec.max(0.1);
    match s.net.data.teleport {
        TeleportState::Charging { target_x, target_y, remaining_sec } => Some(TeleportView {
            from_x: origin.0,
            from_y: origin.1,
            to_x: target_x,
            to_y: target_y,
            progress: (1.0 - remaining_sec / charge_sec).clamp(0.0, 1.0),
            valid: true,
        }),
        TeleportState::Pending { target_x, target_y, .. } => Some(TeleportView {
            from_x: origin.0,
            from_y: origin.1,
            to_x: target_x,
            to_y: target_y,
            progress: 0.05,
            valid: true,
        }),
        TeleportState::Idle => {
            if s.mode != InteractionMode::TeleportAim {
                return None;
            }
            let (sx, sy) = s.last_cursor?;
            let (wx, wy) = s.camera.screen_to_world(sx, sy);
            Some(TeleportView {
                from_x: origin.0,
                from_y: origin.1,
                to_x: wx,
                to_y: wy,
                progress: 0.0,
                valid: tactics::can_teleport_preview(s, wx, wy),
            })
        }
    }
}

fn building_view(
    origin: (f32, f32),
    slot: SlotId,
    hex_size: f32,
    kind: u8,
    level: u8,
    (color_id, is_mine, is_selected): (u8, bool, bool),
    hp_ratio: f32,
) -> BuildingView {
    let (cx, cy) = grid::axial_to_pixel(slot.coord(), hex_size);
    BuildingView {
        kind,
        level,
        color_id,
        is_mine,
        is_selected,
        is_ruin: false,
        center_x: origin.0 + cx,
        center_y: origin.1 + cy,
        rhombus: slot_rhombus_code(slot),
        hp_ratio,
    }
}

fn ruin_view(origin: (f32, f32), slot: SlotId, hex_size: f32, color_id: u8, is_mine: bool) -> BuildingView {
    let (cx, cy) = grid::axial_to_pixel(slot.coord(), hex_size);
    BuildingView {
        kind: 0,
        level: 1,
        color_id,
        is_mine,
        is_selected: false,
        is_ruin: true,
        center_x: origin.0 + cx,
        center_y: origin.1 + cy,
        rhombus: slot_rhombus_code(slot),
        hp_ratio: 1.0,
    }
}

fn hp_ratio(hp: f32, max_hp: f32) -> f32 {
    if max_hp > 0.0 { (hp / max_hp).clamp(0.0, 1.0) } else { 1.0 }
}

fn slot_rhombus_code(slot: SlotId) -> i8 {
    match slot {
        SlotId::Full(_) => -1,
        SlotId::Rhombus(_, sector) => sector as i8,
    }
}
