//! Сборка `FrameView`, `MinimapView` и `ArenaConfigView` для рендера PixiJS за 1 вызов WASM на кадр.
//! Типы DTO вынесены в `dto.rs`, сборка зданий и руин — в `buildings.rs`.

mod buildings;
mod dto;

use std::f32::consts::TAU;

use stratio_core::arena;
use stratio_core::grid;
use stratio_types::{BuildingKind, Rhombus, SlotId, TurretMode};

use crate::arena_view;
use crate::net::TeleportState;
use crate::state::ClientState;
use crate::tactics;
use crate::tools::{EditTool, InteractionMode};

pub use dto::{ArenaConfigView, FrameView, MinimapView};
use dto::{
    AttractorView, CameraView, CrystalView, DroneView, EnemyTeleportView, HitscanShotView,
    HoverSnapView, LongPressView, MeleeHitView, MinimapAttractorView, MinimapPoint, ModeToastView,
    RewardBurstView, ShieldView, TeleportView,
};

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
        .filter(|d| s.smoother.is_drone_revealed(d.id))
        .map(|d| {
            let (x, y, heading) = s.smoother.drone_state(d.id, (d.x, d.y));
            DroneView {
                id: d.id,
                x,
                y,
                heading,
                kind: d.kind as u8,
                hp_ratio: hp_ratio(d.hp, d.max_hp),
                is_mine: Some(d.owner_id) == my_id,
                color_id: d.color_id,
                overheat: arena_view::drone_overheat(s, d),
                spawn_progress: s.smoother.drone_spawn_progress(d.id),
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
            weapon_type: sh.weapon_type as u8,
            splash_radius: sh.splash_radius,
        })
        .collect();

    let melee_hits = std::mem::take(&mut s.net.data.melee_hits)
        .into_iter()
        .map(|m| MeleeHitView {
            drone_id: m.drone_id,
            dir_rad: (f32::from(m.dir_u8) / 256.0) * TAU,
        })
        .collect();

    let reward_bursts = std::mem::take(&mut s.net.data.reward_bursts)
        .into_iter()
        .map(|b| RewardBurstView {
            x: b.x,
            y: b.y,
            kind: b.kind as u8,
            amount: b.amount,
        })
        .collect();

    let hq_level = s.pred.base.hq_level();
    let base_forbidden_r =
        stratio_core::movement::min_ring_target_radius(hq_level, s.pred.base.welzl(), &s.balance);
    let drone_forbidden_r = arena::drone_ring_avoid_radius(hq_level, &s.balance);
    let squad_arc = s.pred.squad_target.map_or_else(Vec::new, |target| {
        let start = tactics::squad_route_origin(s, target);
        arena::sample_ring_avoid_path(start.0, start.1, target.0, target.1, drone_forbidden_r, 24)
    });
    let base_arc = build_arc(s.pred.base_target, s.my_render_origin(), base_forbidden_r);
    let long_press = if matches!(s.mode, InteractionMode::Neutral | InteractionMode::Edit(_)) {
        s.gesture.long_press_progress().and_then(|(sx, sy, progress)| {
            let (wx, wy) = s.camera.screen_to_world(sx, sy);
            tactics::can_long_press_base_order(s, wx, wy).then_some(LongPressView {
                x: sx,
                y: sy,
                progress,
            })
        })
    } else {
        None
    };

    FrameView {
        anim_time: s.smoother.anim_time,
        grid_mode,
        camera: CameraView { offset_x, offset_y, zoom: s.camera.zoom },
        hover: build_hover(s),
        base_overlays: arena_view::build_base_overlays(s),
        buildings: buildings::build_buildings(s),
        tool_badges: buildings::build_tool_badges(s),
        mode_toasts: build_mode_toasts(s),
        drones,
        attractors: build_attractors(s),
        crystals: build_crystals(s),
        shields: build_shields(s),
        teleport: build_teleport(s),
        enemy_teleports: build_enemy_teleports(s),
        vision_circles: build_vision_circles(s),
        squad_arc,
        base_arc,
        hitscan_shots,
        melee_hits,
        reward_bursts,
        long_press,
        edge_zoom_side: s.gesture.edge_zoom_side(),
        haptic_pulse: std::mem::take(&mut s.pending_haptic),
    }
}

pub fn minimap(s: &ClientState) -> MinimapView {
    let origin = s.my_render_origin();
    MinimapView {
        base_x: origin.0,
        base_y: origin.1,
        cam_x: s.camera.x,
        cam_y: s.camera.y,
        target: s.pred.squad_target,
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

fn build_mode_toasts(s: &ClientState) -> Vec<ModeToastView> {
    const FADE_SEC: f32 = 0.45;
    let origin = s.my_render_origin();
    let hex_size = s.balance.world.hex_size;
    let mut out = Vec::with_capacity(s.mode_toasts.len());
    for toast in s.mode_toasts.iter().flatten() {
        let Some(b) = s.pred.base.buildings().get(&toast.slot) else {
            continue;
        };
        let (bx, by) = arena::slot_world_pos(origin.0, origin.1, toast.slot, hex_size);
        let r = s.balance.buildings.spec(b.kind).radius;
        out.push(ModeToastView {
            x: bx,
            y: by - r - 12.0,
            title: toast.title.clone(),
            energy_cost: toast.energy_cost,
            unit: toast.unit.to_string(),
            alpha: (toast.remaining_sec / FADE_SEC).clamp(0.0, 1.0),
        });
    }
    out
}

fn build_arc(target: Option<(f32, f32)>, start: (f32, f32), forbidden_r: f32) -> Vec<f32> {
    target.map_or_else(Vec::new, |(tx, ty)| {
        arena::sample_ring_avoid_path(start.0, start.1, tx, ty, forbidden_r, 24)
    })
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
    let elapsed = s.net.data.since_snapshot_sec;
    s.net
        .data
        .attractors
        .iter()
        .map(|a| {
            let rem = (a.telegraph_remaining_sec - elapsed).max(0.0);
            AttractorView {
                id: a.id,
                x: a.x,
                y: a.y,
                radius: a.radius,
                hp_ratio: hp_ratio(a.hp, a.max_hp),
                telegraph_progress: if a.telegraph_remaining_sec > 0.0 && rem > 0.0 {
                    (1.0 - rem / total_telegraph).clamp(0.01, 1.0)
                } else {
                    0.0
                },
                ring: a.ring,
            }
        })
        .collect()
}

fn build_crystals(s: &ClientState) -> Vec<CrystalView> {
    s.net
        .data
        .crystals
        .iter()
        .map(|c| {
            let (x, y) = s.smoother.crystal_pos(c.id, (c.x, c.y));
            CrystalView {
                id: c.id,
                x,
                y,
                radius: c.radius,
                hp_ratio: hp_ratio(c.hp, c.max_hp),
                is_large: c.is_large,
            }
        })
        .collect()
}

fn build_hover(s: &ClientState) -> Option<HoverSnapView> {
    let tool = s.mode.edit_tool()?;
    let (sx, sy) = s.last_cursor?;
    let (wx, wy) = s.camera.screen_to_world(sx, sy);
    let origin = s.my_render_origin();
    let slot = tool.slot_at_world(wx, wy, true, origin, &s.pred.base, &s.balance);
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
        can_place: tool.can_apply(
            slot,
            &s.pred.base,
            &s.pred.economy,
            s.pred.is_teleporting(),
            &s.balance,
        ),
        center_x: origin.0 + cx,
        center_y: origin.1 + cy,
        range,
        new_hex_centers,
    })
}

fn build_shields(s: &ClientState) -> Vec<ShieldView> {
    let w = &s.balance.world;
    let extra = w.shield_push_extra_radius;
    let elapsed = s.net.data.since_snapshot_sec;
    let make = |origin: (f32, f32),
                zr: f32,
                is_mine: bool,
                color_id: u8,
                sh: stratio_protocol::ShieldSnapshot| {
        let rem = (sh.remaining_sec - elapsed).max(0.0);
        if rem <= 0.0 {
            return None;
        }
        let max_sec = if sh.is_upgrade { w.hq_upgrade_shield_sec } else { w.spawn_protection_sec };
        Some(ShieldView {
            x: origin.0,
            y: origin.1,
            radius: zr + extra,
            is_mine,
            color_id,
            is_upgrade: sh.is_upgrade,
            ratio: (rem / max_sec.max(0.1)).clamp(0.0, 1.0),
        })
    };

    let mut out = Vec::new();
    if let Some(sh) = s.net.data.my_shield
        && let Some(view) = make(s.my_render_origin(), s.net.data.my_zone_radius, true, 0, sh)
    {
        out.push(view);
    }
    for other in &s.net.data.other_bases {
        if let Some(sh) = other.shield {
            let origin = s.smoother.base_pos(other.player_id, (other.x, other.y));
            if let Some(view) = make(origin, other.zone_radius, false, other.color_id, sh) {
                out.push(view);
            }
        }
    }
    out
}

fn build_teleport(s: &ClientState) -> Option<TeleportView> {
    let origin = s.my_render_origin();
    let charge_sec = s.balance.world.teleport_charge_sec.max(0.1);
    let elapsed = s.net.data.since_snapshot_sec;
    let (to_x, to_y, progress, valid) = match s.pred.teleport {
        TeleportState::Charging { target_x, target_y, remaining_sec } => {
            let rem = (remaining_sec - elapsed).max(0.0);
            (target_x, target_y, (1.0 - rem / charge_sec).clamp(0.0, 1.0), true)
        }
        TeleportState::Pending { target_x, target_y } => (target_x, target_y, 0.05, true),
        TeleportState::Idle => match s.mode {
            InteractionMode::TeleportConfirm { x, y, vis_x, vis_y } => {
                (vis_x, vis_y, 0.0, tactics::can_teleport_preview(s, x, y))
            }
            InteractionMode::TeleportAim => match s.last_cursor {
                Some((sx, sy)) => {
                    let (wx, wy) = s.camera.screen_to_world(sx, sy);
                    (wx, wy, 0.0, tactics::can_teleport_preview(s, wx, wy))
                }
                // На мобилке до первого тапа всё равно отдаём свою базу с `progress: 0.0`,
                // чтобы анимация подготовки запускалась сразу при входе в режим.
                None => (origin.0, origin.1, 0.0, true),
            },
            _ => return None,
        },
    };
    Some(TeleportView {
        from_x: origin.0,
        from_y: origin.1,
        to_x,
        to_y,
        progress,
        valid,
        zone_radius: s.net.data.my_zone_radius,
    })
}

fn build_enemy_teleports(s: &ClientState) -> Vec<EnemyTeleportView> {
    let charge_sec = s.balance.world.teleport_charge_sec.max(0.1);
    let elapsed = s.net.data.since_snapshot_sec;
    let mut out = Vec::new();
    for other in &s.net.data.other_bases {
        let origin = s.smoother.base_pos(other.player_id, (other.x, other.y));
        if let Some(tp) = other.teleport {
            let rem = (tp.remaining_sec - elapsed).max(0.0);
            let progress = (1.0 - rem / charge_sec).clamp(0.02, 1.0);
            out.push(EnemyTeleportView {
                x: origin.0,
                y: origin.1,
                progress,
                zone_radius: other.zone_radius,
                color_id: other.color_id,
            });
        } else if other.teleport_aiming {
            out.push(EnemyTeleportView {
                x: origin.0,
                y: origin.1,
                progress: 0.0,
                zone_radius: other.zone_radius,
                color_id: other.color_id,
            });
        }
    }
    out
}

pub(super) fn hp_ratio(hp: f32, max_hp: f32) -> f32 {
    if max_hp > 0.0 { (hp / max_hp).clamp(0.0, 1.0) } else { 1.0 }
}

pub(super) fn slot_rhombus_code(slot: SlotId) -> i8 {
    match slot {
        SlotId::Full(_) => -1,
        SlotId::Rhombus(_, sector) => sector as i8,
    }
}
