//! Геометрия территории баз, внешних периметров `open_hexes`, линий связи Узлов,
//! превью новых гексов Узла и расчёт перегрева дронов в внутренних кольцах.

use std::collections::BTreeSet;

use serde::Serialize;
use stratio_core::arena;
use stratio_core::building;
use stratio_core::grid::{self, AxialCoord};
use stratio_core::types::BuildingKind;
use stratio_protocol::{DroneSnapshot, NetDroneRole};
use tsify_next::Tsify;

use crate::net;
use crate::state::ClientState;

/// Внешняя территория, сетка, связи Узлов и подпись одной видимой базы.
#[derive(Tsify, Serialize)]
pub struct BaseOverlayView {
    pub player_id: u32,
    pub is_mine: bool,
    pub color_id: u8,
    pub nickname: String,
    pub is_leader: bool,
    pub label_x: f32,
    pub label_y: f32,
    pub hex_centers: Vec<f32>,
    pub occupied_flags: Vec<u8>,
    pub perimeter_edges: Vec<f32>,
    pub node_links: Vec<f32>,
}

/// Параметры метаданных одной базы для сборки её оверлея.
struct OverlayMeta<'a> {
    player_id: u32,
    is_mine: bool,
    color_id: u8,
    nickname: &'a str,
    is_leader: bool,
    origin: (f32, f32),
}

/// Собирает территории, внешние периметры, связи Узлов и подписи для своей и всех видимых баз.
pub fn build_base_overlays(s: &ClientState) -> Vec<BaseOverlayView> {
    let hex_size = s.balance.world.hex_size;
    let leader_name = s
        .net
        .data
        .leaderboard
        .first()
        .filter(|e| e.score > 0)
        .map(|e| e.nickname.as_str());

    let mut overlays = Vec::with_capacity(1 + s.net.data.other_bases.len());

    // 1. Своя база.
    let my_origin = s.my_render_origin();
    let my_id = s.net.my_player_id().unwrap_or(0);
    let my_nodes: Vec<AxialCoord> = s
        .base
        .buildings()
        .iter()
        .filter_map(|(&slot, b)| (b.kind == BuildingKind::Node).then_some(slot.coord()))
        .collect();
    let my_occupied: BTreeSet<AxialCoord> = s.base.buildings().keys().map(|slot| slot.coord()).collect();
    overlays.push(build_one_overlay(
        OverlayMeta {
            player_id: my_id,
            is_mine: true,
            color_id: 0,
            nickname: &s.net.my_nickname,
            is_leader: leader_name == Some(s.net.my_nickname.as_str()) && !s.net.my_nickname.is_empty(),
            origin: my_origin,
        },
        s.base.open_hexes(),
        Some(&my_occupied),
        &my_nodes,
        hex_size,
    ));

    // 2. Видимые чужие базы (восстанавливаем `open_hexes` по уровню Ядра и Узлам).
    let node_hex_r = s.balance.buildings.node_hex_radius;
    for other in &s.net.data.other_bases {
        let origin = s.smoother.base_pos(other.player_id, (other.x, other.y));
        let mut hq_level = 1u8;
        let mut nodes = Vec::new();
        for b in &other.buildings {
            match net::decode_building_kind(b.kind) {
                BuildingKind::Hq => hq_level = b.level,
                BuildingKind::Node => {
                    if let Some(slot) = net::decode_slot(b.slot) {
                        nodes.push(slot.coord());
                    }
                }
                _ => {}
            }
        }
        let mut open = BTreeSet::new();
        grid::insert_hex_disk(AxialCoord { q: 0, r: 0 }, arena::core_hex_radius(hq_level), &mut open);
        for &coord in &nodes {
            grid::insert_hex_disk(coord, node_hex_r, &mut open);
        }
        overlays.push(build_one_overlay(
            OverlayMeta {
                player_id: other.player_id,
                is_mine: false,
                color_id: other.color_id,
                nickname: &other.nickname,
                is_leader: leader_name == Some(other.nickname.as_str()),
                origin,
            },
            &open,
            None,
            &nodes,
            hex_size,
        ));
    }
    overlays
}

/// Возвращает центры `[x0, y0, ...]` НОВЫХ гексов, которые откроет Узел, поставленный в `center`.
pub fn node_preview_new_hexes(s: &ClientState, center: AxialCoord) -> Vec<f32> {
    let hex_size = s.balance.world.hex_size;
    let origin = s.my_render_origin();
    let mut disk = BTreeSet::new();
    grid::insert_hex_disk(center, s.balance.buildings.node_hex_radius, &mut disk);

    let mut out = Vec::new();
    for coord in disk {
        if !s.base.open_hexes().contains(&coord) {
            let (cx, cy) = grid::axial_to_pixel(coord, hex_size);
            out.extend_from_slice(&[origin.0 + cx, origin.1 + cy]);
        }
    }
    out
}

/// Вычисляет уровень перегрева дрона (`tier_diff > 0`) при заходе во внутренние кольца.
pub fn drone_overheat(s: &ClientState, d: &DroneSnapshot) -> u8 {
    let ring = arena::ring_of_point(d.x, d.y, &s.balance);
    if ring >= 3 {
        return 0;
    }

    let (owner_hq_level, has_upgrade_shield, wcx, wcy, welzl_r) =
        if Some(d.owner_id) == s.net.my_player_id() {
            let origin = s.my_render_origin();
            let welzl = s.base.welzl();
            (
                s.base.hq_level(),
                s.net.data.my_shield.is_some_and(|sh| sh.is_upgrade),
                origin.0 + welzl.x,
                origin.1 + welzl.y,
                welzl.radius,
            )
        } else if let Some(base) = s.net.data.other_bases.iter().find(|b| b.player_id == d.owner_id)
        {
            let lvl = base
                .buildings
                .iter()
                .find(|b| net::decode_building_kind(b.kind) == BuildingKind::Hq)
                .map_or(1, |b| b.level);
            (
                lvl,
                base.shield.is_some_and(|sh| sh.is_upgrade),
                base.x + base.welzl_x,
                base.y + base.welzl_y,
                base.welzl_radius,
            )
        } else {
            return 0;
        };

    let in_dock = d.role == NetDroneRole::Garrison
        || (d.x - wcx).hypot(d.y - wcy) <= arena::dock_radius(welzl_r, &s.balance);
    if has_upgrade_shield && in_dock {
        0
    } else {
        owner_hq_level.saturating_sub(ring)
    }
}

fn build_one_overlay(
    meta: OverlayMeta<'_>,
    open_hexes: &BTreeSet<AxialCoord>,
    occupied: Option<&BTreeSet<AxialCoord>>,
    nodes: &[AxialCoord],
    hex_size: f32,
) -> BaseOverlayView {
    let mut hex_centers = Vec::with_capacity(open_hexes.len() * 2);
    let mut occupied_flags = Vec::with_capacity(if occupied.is_some() { open_hexes.len() } else { 0 });
    let mut perimeter_edges = Vec::new();
    let mut min_top_y = meta.origin.1 - hex_size;

    for &coord in open_hexes {
        let (lx, ly) = grid::axial_to_pixel(coord, hex_size);
        let cx = meta.origin.0 + lx;
        let cy = meta.origin.1 + ly;
        hex_centers.extend_from_slice(&[cx, cy]);
        if let Some(occ) = occupied {
            occupied_flags.push(u8::from(occ.contains(&coord)));
        }
        if cy - hex_size < min_top_y {
            min_top_y = cy - hex_size;
        }
        for (edge_idx, &(dq, dr)) in building::HEX_EDGE_OFFSETS.iter().enumerate() {
            let neighbor = AxialCoord { q: coord.q + dq, r: coord.r + dr };
            if !open_hexes.contains(&neighbor) {
                let (v0x, v0y) = grid::unit_hex_vertex(edge_idx);
                let (v1x, v1y) = grid::unit_hex_vertex(edge_idx + 1);
                perimeter_edges.extend_from_slice(&[
                    cx + v0x * hex_size,
                    cy + v0y * hex_size,
                    cx + v1x * hex_size,
                    cy + v1y * hex_size,
                ]);
            }
        }
    }

    let node_links = build_node_links(meta.origin, nodes, hex_size);
    BaseOverlayView {
        player_id: meta.player_id,
        is_mine: meta.is_mine,
        color_id: meta.color_id,
        nickname: meta.nickname.to_string(),
        is_leader: meta.is_leader,
        label_x: meta.origin.0,
        label_y: min_top_y - 12.0,
        hex_centers,
        occupied_flags,
        perimeter_edges,
        node_links,
    }
}

/// Строит отрезки `[x0, y0, x1, y1, ...]` от каждого Узла к ближайшему Узлу ближе к Ядру или к `(0, 0)`.
fn build_node_links(origin: (f32, f32), nodes: &[AxialCoord], hex_size: f32) -> Vec<f32> {
    let mut links = Vec::with_capacity(nodes.len() * 4);
    let coords_px: Vec<(f32, f32, f32)> = nodes
        .iter()
        .map(|&c| {
            let (lx, ly) = grid::axial_to_pixel(c, hex_size);
            (lx, ly, lx.hypot(ly))
        })
        .collect();

    for &(nx, ny, ndist) in &coords_px {
        let mut best_parent = (0.0f32, 0.0f32);
        let mut best_dist = ndist;
        for &(ox, oy, odist) in &coords_px {
            if odist + 1.0 < ndist {
                let d = (nx - ox).hypot(ny - oy);
                if d < best_dist {
                    best_dist = d;
                    best_parent = (ox, oy);
                }
            }
        }
        links.extend_from_slice(&[
            origin.0 + nx,
            origin.1 + ny,
            origin.0 + best_parent.0,
            origin.1 + best_parent.1,
        ]);
    }
    links
}
