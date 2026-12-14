//! Сериализуемые DTO-структуры рендера с автогенерацией TypeScript-типов (`tsify-next`).
//! `step_frame` возвращает весь `FrameView` (включая Аттракторы, круги обзора и полярные дуги)
//! за 1 вызов WASM на кадр без ручного `client/src/renderer/types.ts`.

use std::f32::consts::TAU;

use serde::Serialize;
use stratio_core::arena;
use stratio_core::building;
use stratio_core::grid::{self, Rhombus};
use stratio_core::types::{BuildingKind, SlotId, TurretMode};
use tsify_next::Tsify;

use crate::arena_view::{self, BaseOverlayView};
use crate::net::{self, TeleportState};
use crate::smoothing;
use crate::state::ClientState;
use crate::tactics;
use crate::tools::{EditTool, InteractionMode};

#[derive(Tsify, Serialize)]
#[tsify(into_wasm_abi)]
pub struct ArenaConfigView {
    pub hex_size: f32,
    pub ring1_radius: f32,
    pub ring2_radius: f32,
    pub map_radius: f32,
    pub r_eq: f32,
}

#[derive(Tsify, Serialize)]
pub struct CameraView {
    pub offset_x: f32,
    pub offset_y: f32,
    pub zoom: f32,
}

#[derive(Tsify, Serialize)]
pub struct HoverSnapView {
    pub rhombus: i8,
    pub tool_code: i8,
    pub can_place: bool,
    pub center_x: f32,
    pub center_y: f32,
    pub range: f32,
    pub new_hex_centers: Vec<f32>,
}

#[derive(Tsify, Serialize)]
pub struct BuildingView {
    pub kind: u8,
    pub level: u8,
    pub is_mine: bool,
    pub is_selected: bool,
    pub is_ruin: bool,
    pub center_x: f32,
    pub center_y: f32,
    /// Предвычисленный геометрический центр корпуса (для ромба — середина главной диагонали).
    pub mid_x: f32,
    pub mid_y: f32,
    pub rhombus: i8,
    pub hp_ratio: f32,
    pub turret_mode: u8,
    pub turret_angle: f32,
    pub barracks_paused: bool,
    pub barracks_drone: u8,
    pub repair_progress: f32,
    pub ruin_ratio: f32,
    pub hit_flash: f32,
    pub shake_x: f32,
    pub shake_y: f32,
    pub hq_upgrade_ready: bool,
}

#[derive(Tsify, Serialize)]
pub struct DroneView {
    pub id: u32,
    pub x: f32,
    pub y: f32,
    pub heading: f32,
    pub kind: u8,
    pub hp_ratio: f32,
    pub is_mine: bool,
    pub overheat: u8,
}

#[derive(Tsify, Serialize)]
pub struct AttractorView {
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    pub hp_ratio: f32,
    pub telegraph_progress: f32,
    pub ring: u8,
}

#[derive(Tsify, Serialize)]
pub struct ShieldView {
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    pub is_mine: bool,
    pub is_upgrade: bool,
    pub ratio: f32,
}

#[derive(Tsify, Serialize)]
pub struct TeleportView {
    pub from_x: f32,
    pub from_y: f32,
    pub to_x: f32,
    pub to_y: f32,
    pub progress: f32,
    pub valid: bool,
    pub zone_radius: f32,
}

#[derive(Tsify, Serialize)]
pub struct HitscanShotView {
    pub from_x: f32,
    pub from_y: f32,
    pub to_x: f32,
    pub to_y: f32,
    pub weapon_type: u8,
}

#[derive(Tsify, Serialize)]
pub struct MeleeHitView {
    pub drone_id: u32,
    pub dir_rad: f32,
}

/// Единый пакет данных одного кадра рендера (`stage.ts` получает всё за 1 вызов WASM).
#[derive(Tsify, Serialize)]
#[tsify(into_wasm_abi)]
pub struct FrameView {
    pub anim_time: f32,
    pub grid_mode: u8,
    pub camera: CameraView,
    pub hover: Option<HoverSnapView>,
    pub base_overlays: Vec<BaseOverlayView>,
    pub buildings: Vec<BuildingView>,
    pub drones: Vec<DroneView>,
    pub attractors: Vec<AttractorView>,
    pub shields: Vec<ShieldView>,
    pub teleport: Option<TeleportView>,
    pub vision_circles: Vec<f32>,
    pub squad_arc: Vec<f32>,
    pub base_arc: Vec<f32>,
    pub hitscan_shots: Vec<HitscanShotView>,
    pub melee_hits: Vec<MeleeHitView>,
}

#[derive(Tsify, Serialize)]
pub struct MinimapPoint {
    pub x: f32,
    pub y: f32,
}

#[derive(Tsify, Serialize)]
pub struct TopLeaderView {
    pub x: f32,
    pub y: f32,
    pub color_id: u8,
}

#[derive(Tsify, Serialize)]
pub struct MinimapAttractorView {
    pub x: f32,
    pub y: f32,
    pub ring: u8,
    pub is_telegraph: bool,
}

#[derive(Tsify, Serialize)]
#[tsify(into_wasm_abi)]
pub struct MinimapView {
    pub base_x: f32,
    pub base_y: f32,
    pub cam_x: f32,
    pub cam_y: f32,
    pub target: Option<(f32, f32)>,
    pub top_leaders: Vec<TopLeaderView>,
    pub intruder_pings: Vec<MinimapPoint>,
    pub red_fog: Vec<MinimapPoint>,
    pub attractors: Vec<MinimapAttractorView>,
}

pub fn arena_config(s: &ClientState) -> ArenaConfigView {
    let w = &s.balance.world;
    ArenaConfigView {
        hex_size: w.hex_size,
        ring1_radius: w.ring1_radius,
        ring2_radius: w.ring2_radius,
        map_radius: w.map_radius,
        r_eq: arena::equilibrium_radius(2, &s.balance),
    }
}

pub fn frame_view(s: &mut ClientState) -> FrameView {
    let (offset_x, offset_y) = s.camera.world_screen_offset();
    let my_id = s.net.my_player_id();
    let drones = s
        .net
        .data
        .drones
        .iter()
        .map(|d| {
            let (x, y, heading) = s.smoother.drone_state(d.id, (d.x, d.y));
            DroneView {
                id: d.id,
                x,
                y,
                heading,
                kind: net::decode_drone_kind(d.kind).to_u8(),
                hp_ratio: hp_ratio(d.hp, d.max_hp),
                is_mine: Some(d.owner_id) == my_id,
                overheat: arena_view::drone_overheat(s, d),
            }
        })
        .collect();

    let grid_mode = match s.mode {
        InteractionMode::Edit(EditTool::Build(BuildingKind::Generator)) => 2,
        InteractionMode::Edit(EditTool::Build(_)) => 1,
        _ => 0,
    };

    let hitscan_shots = std::mem::take(&mut s.net.data.hitscan_shots)
        .into_iter()
        .map(|sh| HitscanShotView {
            from_x: sh.from_x,
            from_y: sh.from_y,
            to_x: sh.to_x,
            to_y: sh.to_y,
            weapon_type: net::weapon_type_code(sh.weapon_type),
        })
        .collect();

    let melee_hits = std::mem::take(&mut s.net.data.melee_hits)
        .into_iter()
        .map(|m| MeleeHitView {
            drone_id: m.drone_id,
            dir_rad: (f32::from(m.dir_u8) / 256.0) * TAU,
        })
        .collect();

    FrameView {
        anim_time: s.smoother.anim_time,
        grid_mode,
        camera: CameraView { offset_x, offset_y, zoom: s.camera.zoom },
        hover: build_hover(s),
        base_overlays: arena_view::build_base_overlays(s),
        buildings: build_buildings(s),
        drones,
        attractors: build_attractors(s),
        shields: build_shields(s),
        teleport: build_teleport(s),
        vision_circles: build_vision_circles(s),
        squad_arc: build_squad_arc(s),
        base_arc: build_base_arc(s),
        hitscan_shots,
        melee_hits,
    }
}

pub fn minimap(s: &ClientState) -> MinimapView {
    let origin = s.my_render_origin();
    MinimapView {
        base_x: origin.0,
        base_y: origin.1,
        cam_x: s.camera.x,
        cam_y: s.camera.y,
        target: s.squad_target,
        top_leaders: s
            .net
            .data
            .top_leaders
            .iter()
            .map(|l| TopLeaderView { x: l.x, y: l.y, color_id: l.color_id })
            .collect(),
        intruder_pings: s
            .net
            .data
            .intruder_pings
            .iter()
            .map(|p| MinimapPoint { x: p.x, y: p.y })
            .collect(),
        red_fog: s
            .net
            .data
            .red_fog
            .iter()
            .map(|f| MinimapPoint { x: f.x, y: f.y })
            .collect(),
        attractors: s
            .net
            .data
            .attractors
            .iter()
            .map(|a| MinimapAttractorView {
                x: a.x,
                y: a.y,
                ring: a.ring,
                is_telegraph: a.telegraph_remaining_sec > 0.0,
            })
            .collect(),
    }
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

fn build_squad_arc(s: &ClientState) -> Vec<f32> {
    match s.squad_target {
        None => Vec::new(),
        Some((tx, ty)) => {
            let start = tactics::squad_centroid(s);
            arena::sample_polar_arc(start.0, start.1, tx, ty, 24)
        }
    }
}

fn build_base_arc(s: &ClientState) -> Vec<f32> {
    match s.base_route_target {
        None => Vec::new(),
        Some((tx, ty)) => {
            let origin = s.my_render_origin();
            arena::sample_polar_arc(origin.0, origin.1, tx, ty, 24)
        }
    }
}

fn build_vision_circles(s: &ClientState) -> Vec<f32> {
    let mut out = Vec::with_capacity(s.vision_cache.len() * 3);
    for c in &s.vision_cache {
        out.extend_from_slice(&[c.x, c.y, c.radius]);
    }
    out
}

fn build_attractors(s: &ClientState) -> Vec<AttractorView> {
    let total_telegraph = s.balance.pve.attractor.telegraph_sec.max(0.1);
    s.net
        .data
        .attractors
        .iter()
        .map(|a| AttractorView {
            x: a.x,
            y: a.y,
            radius: a.radius,
            hp_ratio: hp_ratio(a.hp, a.max_hp),
            telegraph_progress: if a.telegraph_remaining_sec > 0.0 {
                (1.0 - a.telegraph_remaining_sec / total_telegraph).clamp(0.01, 1.0)
            } else {
                0.0
            },
            ring: a.ring,
        })
        .collect()
}

fn build_buildings(s: &ClientState) -> Vec<BuildingView> {
    let hex_size = s.balance.world.hex_size;
    let ruin_max = s.balance.buildings.ruin_sec.max(0.1);
    let origin = s.my_render_origin();
    let selected = s.mode.selected_slot();
    let my_pid = s.net.my_player_id().unwrap_or(0);
    let hq_slot = tactics::hq_slot();
    let hq_ready = building::can_upgrade(&s.base, hq_slot)
        && s.economy.can_afford(building::upgrade_cost(
            BuildingKind::Hq,
            s.base.hq_level() + 1,
            &s.balance,
        ));

    let mut list = Vec::with_capacity(s.base.buildings().len() + s.base.ruins().len());

    for (&slot, b) in s.base.buildings() {
        let key = smoothing::building_key(my_pid, slot);
        let (hit_flash, shake_x, shake_y) = s.smoother.building_hit(key);
        let (cx, cy) = grid::axial_to_pixel(slot.coord(), hex_size);
        let center_x = origin.0 + cx;
        let center_y = origin.1 + cy;
        let (mid_x, mid_y) = slot_mid_point(center_x, center_y, slot, hex_size);
        let ratio = hp_ratio(b.hp, b.max_hp);
        let (barracks_paused, barracks_drone) =
            b.barracks_info().map_or((false, 0), |(p, d)| (p, d.to_u8()));
        list.push(BuildingView {
            kind: b.kind.to_u8(),
            level: b.level,
            is_mine: true,
            is_selected: selected == Some(slot),
            is_ruin: false,
            center_x,
            center_y,
            mid_x,
            mid_y,
            rhombus: slot_rhombus_code(slot),
            hp_ratio: ratio,
            turret_mode: b.turret_mode().map_or(0, |m| m.to_u8()),
            turret_angle: s.smoother.turret_angle(key),
            barracks_paused,
            barracks_drone,
            repair_progress: if b.repair.is_some() { ratio.max(0.05) } else { -1.0 },
            ruin_ratio: 0.0,
            hit_flash,
            shake_x,
            shake_y,
            hq_upgrade_ready: b.kind == BuildingKind::Hq && hq_ready,
        });
    }
    for (&slot, &rem_sec) in s.base.ruins() {
        list.push(ruin_view(origin, slot, hex_size, true, (rem_sec / ruin_max).clamp(0.0, 1.0)));
    }

    for other in &s.net.data.other_bases {
        let o_origin = s.smoother.base_pos(other.player_id, (other.x, other.y));
        for b in &other.buildings {
            if let Some(slot) = net::decode_slot(b.slot) {
                let key = smoothing::building_key(other.player_id, slot);
                let (hit_flash, shake_x, shake_y) = s.smoother.building_hit(key);
                let (cx, cy) = grid::axial_to_pixel(slot.coord(), hex_size);
                let center_x = o_origin.0 + cx;
                let center_y = o_origin.1 + cy;
                let (mid_x, mid_y) = slot_mid_point(center_x, center_y, slot, hex_size);
                let ratio = hp_ratio(b.hp, b.max_hp);
                list.push(BuildingView {
                    kind: net::decode_building_kind(b.kind).to_u8(),
                    level: b.level,
                    is_mine: false,
                    is_selected: false,
                    is_ruin: false,
                    center_x,
                    center_y,
                    mid_x,
                    mid_y,
                    rhombus: slot_rhombus_code(slot),
                    hp_ratio: ratio,
                    turret_mode: net::decode_turret_mode(b.turret_mode).to_u8(),
                    turret_angle: s.smoother.turret_angle(key),
                    barracks_paused: b.barracks_paused,
                    barracks_drone: net::decode_drone_kind(b.barracks_drone).to_u8(),
                    repair_progress: if b.repair.is_some() { ratio.max(0.05) } else { -1.0 },
                    ruin_ratio: 0.0,
                    hit_flash,
                    shake_x,
                    shake_y,
                    hq_upgrade_ready: false,
                });
            }
        }
        for r in &other.ruins {
            if let Some(slot) = net::decode_slot(r.slot) {
                list.push(ruin_view(o_origin, slot, hex_size, false, (r.remaining_sec / ruin_max).clamp(0.0, 1.0)));
            }
        }
    }
    list
}

fn build_hover(s: &ClientState) -> Option<HoverSnapView> {
    let tool = s.mode.edit_tool()?;
    let (sx, sy) = s.last_cursor?;
    let (wx, wy) = s.camera.screen_to_world(sx, sy);
    let origin = s.my_render_origin();
    let slot = tool.slot_at_world(wx, wy, true, origin, &s.base, &s.balance);
    let (cx, cy) = grid::axial_to_pixel(slot.coord(), s.balance.world.hex_size);
    let range = match tool {
        EditTool::Build(BuildingKind::Turret) => {
            s.balance.combat.turret_level_stats(TurretMode::Autocannon, 1).range
        }
        _ => 0.0,
    };
    let new_hex_centers = match tool {
        EditTool::Build(BuildingKind::Node) => arena_view::node_preview_new_hexes(s, slot.coord()),
        _ => Vec::new(),
    };
    Some(HoverSnapView {
        rhombus: slot_rhombus_code(slot),
        tool_code: tool.to_code(),
        can_place: tool.can_apply(slot, &s.base, &s.economy, &s.balance),
        center_x: origin.0 + cx,
        center_y: origin.1 + cy,
        range,
        new_hex_centers,
    })
}

fn build_shields(s: &ClientState) -> Vec<ShieldView> {
    let w = &s.balance.world;
    let extra = w.shield_push_extra_radius;
    let shield_ratio = |rem: f32, is_upgrade: bool| {
        let max_sec = if is_upgrade { w.hq_upgrade_shield_sec } else { w.spawn_protection_sec };
        (rem / max_sec.max(0.1)).clamp(0.0, 1.0)
    };

    let mut out = Vec::new();
    if let Some(sh) = s.net.data.my_shield {
        let origin = s.my_render_origin();
        out.push(ShieldView {
            x: origin.0,
            y: origin.1,
            radius: s.net.data.my_zone_radius + extra,
            is_mine: true,
            is_upgrade: sh.is_upgrade,
            ratio: shield_ratio(sh.remaining_sec, sh.is_upgrade),
        });
    }
    for other in &s.net.data.other_bases {
        if let Some(sh) = other.shield {
            let origin = s.smoother.base_pos(other.player_id, (other.x, other.y));
            out.push(ShieldView {
                x: origin.0,
                y: origin.1,
                radius: other.zone_radius + extra,
                is_mine: false,
                is_upgrade: sh.is_upgrade,
                ratio: shield_ratio(sh.remaining_sec, sh.is_upgrade),
            });
        }
    }
    out
}

fn build_teleport(s: &ClientState) -> Option<TeleportView> {
    let origin = s.my_render_origin();
    let charge_sec = s.balance.world.teleport_charge_sec.max(0.1);
    let zone_radius = s.net.data.my_zone_radius;
    match s.net.data.teleport {
        TeleportState::Charging { target_x, target_y, remaining_sec } => Some(TeleportView {
            from_x: origin.0,
            from_y: origin.1,
            to_x: target_x,
            to_y: target_y,
            progress: (1.0 - remaining_sec / charge_sec).clamp(0.0, 1.0),
            valid: true,
            zone_radius,
        }),
        TeleportState::Pending { target_x, target_y, .. } => Some(TeleportView {
            from_x: origin.0,
            from_y: origin.1,
            to_x: target_x,
            to_y: target_y,
            progress: 0.05,
            valid: true,
            zone_radius,
        }),
        TeleportState::Idle => match s.mode {
            InteractionMode::TeleportConfirm { x, y } => Some(TeleportView {
                from_x: origin.0,
                from_y: origin.1,
                to_x: x,
                to_y: y,
                progress: 0.0,
                valid: tactics::can_teleport_preview(s, x, y),
                zone_radius,
            }),
            InteractionMode::TeleportAim => {
                let (sx, sy) = s.last_cursor?;
                let (wx, wy) = s.camera.screen_to_world(sx, sy);
                Some(TeleportView {
                    from_x: origin.0,
                    from_y: origin.1,
                    to_x: wx,
                    to_y: wy,
                    progress: 0.0,
                    valid: tactics::can_teleport_preview(s, wx, wy),
                    zone_radius,
                })
            }
            _ => None,
        },
    }
}

fn ruin_view(
    origin: (f32, f32),
    slot: SlotId,
    hex_size: f32,
    is_mine: bool,
    ruin_ratio: f32,
) -> BuildingView {
    let (cx, cy) = grid::axial_to_pixel(slot.coord(), hex_size);
    let center_x = origin.0 + cx;
    let center_y = origin.1 + cy;
    let (mid_x, mid_y) = slot_mid_point(center_x, center_y, slot, hex_size);
    BuildingView {
        kind: 0,
        level: 1,
        is_mine,
        is_selected: false,
        is_ruin: true,
        center_x,
        center_y,
        mid_x,
        mid_y,
        rhombus: slot_rhombus_code(slot),
        hp_ratio: 1.0,
        turret_mode: 0,
        turret_angle: 0.0,
        barracks_paused: false,
        barracks_drone: 0,
        repair_progress: -1.0,
        ruin_ratio,
        hit_flash: 0.0,
        shake_x: 0.0,
        shake_y: 0.0,
        hq_upgrade_ready: false,
    }
}

/// Вычисляет геометрический центр корпуса здания: для гекса — `(center_x, center_y)`,
/// для ромба — середина его главной диагонали.
fn slot_mid_point(center_x: f32, center_y: f32, slot: SlotId, hex_size: f32) -> (f32, f32) {
    match slot {
        SlotId::Full(_) => (center_x, center_y),
        SlotId::Rhombus(_, sector) => {
            let verts = grid::unit_rhombus_vertices(sector);
            (center_x + verts[4] * hex_size * 0.5, center_y + verts[5] * hex_size * 0.5)
        }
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
