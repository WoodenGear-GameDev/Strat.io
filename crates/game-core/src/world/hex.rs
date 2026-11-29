use std::collections::HashSet;
use std::f32::consts::TAU;

use crate::config::WorldConfig;

pub type TriCoord = (i32, i32, u8);

pub const HEX_EDGE_DIRS: [(i32, i32); 6] = [(1, 0), (0, 1), (-1, 1), (-1, 0), (0, -1), (1, -1)];

const SQRT3: f32 = 1.7320508;

#[inline]
pub fn hex_corner(i: u8, hex_size: f32) -> (f32, f32) {
    let half_w = hex_size * (SQRT3 * 0.5);
    let half_h = hex_size * 0.5;
    match i % 6 {
        0 => (half_w, -half_h),
        1 => (half_w, half_h),
        2 => (0.0, hex_size),
        3 => (-half_w, half_h),
        4 => (-half_w, -half_h),
        _ => (0.0, -hex_size),
    }
}

pub fn is_large_building(kind: u8) -> bool {
    kind == 0 || kind == 2 || kind == 3 || kind == 5 || kind == 6
}

#[inline]
pub fn hex_to_rel(q: i32, r: i32, hex_size: f32) -> (f32, f32) {
    let qf = q as f32;
    let rf = r as f32;
    let x = hex_size * (SQRT3 * qf + (SQRT3 * 0.5) * rf);
    let y = hex_size * 1.5 * rf;
    (x, y)
}

#[inline]
pub fn rel_to_hex_round(x: f32, y: f32, hex_size: f32) -> (i32, i32) {
    let inv = 1.0 / hex_size.max(1.0);
    let qf = ((SQRT3 / 3.0) * x - (1.0 / 3.0) * y) * inv;
    let rf = ((2.0 / 3.0) * y) * inv;
    let sf = -qf - rf;

    let mut rq = qf.round();
    let mut rr = rf.round();
    let rs = sf.round();

    let q_diff = (rq - qf).abs();
    let r_diff = (rr - rf).abs();
    let s_diff = (rs - sf).abs();

    if q_diff > r_diff && q_diff > s_diff {
        rq = -rr - rs;
    } else if r_diff > s_diff {
        rr = -rq - rs;
    }

    (rq as i32, rr as i32)
}

pub fn hex_dist(q1: i32, r1: i32, q2: i32, r2: i32) -> i32 {
    ((q1 - q2).abs() + (q1 + r1 - q2 - r2).abs() + (r1 - r2).abs()) / 2
}

#[inline]
pub fn hex_vertex(q: i32, r: i32, i: u8, hex_size: f32) -> (f32, f32) {
    let (cx, cy) = hex_to_rel(q, r, hex_size);
    let (ox, oy) = hex_corner(i, hex_size);
    (cx + ox, cy + oy)
}

pub fn collect_rhombuses(
    open_hexes: &HashSet<(i32, i32)>,
    hex_size: f32,
) -> Vec<([TriCoord; 2], (f32, f32))> {
    let mut out = Vec::with_capacity(open_hexes.len() * 3);
    for &(q, r) in open_hexes {
        let (cx, cy) = hex_to_rel(q, r, hex_size);
        for sector in 0..3_u8 {
            let s = sector * 2;
            let s_next = s + 1;
            let (ox1, oy1) = hex_corner(s_next, hex_size);
            out.push((
                [(q, r, s), (q, r, s_next)],
                (cx + ox1 * 0.5, cy + oy1 * 0.5),
            ));
        }
    }
    out
}

/// Returns `(hex_q, hex_r, occupied_triangles)` for a building at `(rel_x, rel_y)`.
pub fn building_triangles(
    kind: u8,
    rel_x: f32,
    rel_y: f32,
    hex_size: f32,
) -> (i32, i32, Vec<TriCoord>) {
    let (q, r) = rel_to_hex_round(rel_x, rel_y, hex_size);
    if is_large_building(kind) {
        let tris = (0..6_u8).map(|s| (q, r, s)).collect();
        (q, r, tris)
    } else {
        let (cx, cy) = hex_to_rel(q, r, hex_size);
        let mut best_sector = 0_u8;
        let mut best_d2 = f32::INFINITY;
        for sector in 0..3_u8 {
            let s_next = sector * 2 + 1;
            let (ox1, oy1) = hex_corner(s_next, hex_size);
            let mx = cx + ox1 * 0.5;
            let my = cy + oy1 * 0.5;
            let dx = mx - rel_x;
            let dy = my - rel_y;
            let d2 = dx * dx + dy * dy;
            if d2 < best_d2 {
                best_d2 = d2;
                best_sector = sector;
            }
        }
        let s = best_sector * 2;
        (q, r, vec![(q, r, s), (q, r, s + 1)])
    }
}

/// Returns the 3 triangles sharing an edge with `(q, r, s)`:
/// 2 internal neighbors in the same hex and 1 external neighbor across the hex edge.
#[inline]
pub fn tri_neighbors((q, r, s): TriCoord) -> [TriCoord; 3] {
    let (dq, dr) = HEX_EDGE_DIRS[s as usize];
    [
        (q, r, (s + 1) % 6),
        (q, r, (s + 5) % 6),
        (q + dq, r + dr, (s + 3) % 6),
    ]
}

pub fn core_hex_radius(level: u8) -> i32 {
    match level {
        0 | 1 => 1,
        _ => 2,
    }
}

pub(super) fn insert_hex_disk(
    center_q: i32,
    center_r: i32,
    hex_r: i32,
    out: &mut HashSet<(i32, i32)>,
) {
    for dq in -hex_r..=hex_r {
        let min_dr = (-hex_r).max(-dq - hex_r);
        let max_dr = hex_r.min(-dq + hex_r);
        for dr in min_dr..=max_dr {
            out.insert((center_q + dq, center_r + dr));
        }
    }
}

#[inline]
pub fn hq_zone_radius(base: f32, lv2_plus: f32, level: u8) -> f32 {
    match level {
        0 | 1 => base,
        _ => lv2_plus,
    }
}

#[inline]
pub fn beacon_ext_radius(hex_size: f32, node_hex_radius: i32) -> f32 {
    (node_hex_radius.max(1) as f32) * hex_size * SQRT3
}

#[inline]
pub fn ring_for_radius_with(r: f32, ring1_r: f32, ring2_r: f32) -> u8 {
    if r < ring1_r {
        1
    } else if r < ring2_r {
        2
    } else {
        3
    }
}

#[inline]
pub fn min_radius_for_hq_with(hq_lvl: u8, zone_radius: f32, cfg: &WorldConfig) -> f32 {
    match hq_lvl {
        0 | 1 => 0.0,
        2 => (cfg.ring1_radius + zone_radius + cfg.ring_margin).min(cfg.map_radius - zone_radius),
        _ => (cfg.ring2_radius + zone_radius + cfg.ring_margin).min(cfg.map_radius - zone_radius),
    }
}

#[inline]
pub fn equilibrium_radius_with(hq_lvl: u8, cfg: &WorldConfig) -> f32 {
    match hq_lvl {
        0 | 1 => cfg.ring1_radius * 0.5,
        2 => (cfg.ring1_radius + cfg.ring2_radius) * 0.5,
        _ => (cfg.ring2_radius + cfg.map_radius) * 0.5,
    }
}

/// Computes movement direction from `(ux, uy)` to `(tx, ty)` in polar coordinates `(r, theta)`
/// so long routes curve along arena rings and never chord-cut into lower-ring pressure fields.
pub(super) fn polar_move_dir(
    ux: f32,
    uy: f32,
    tx: f32,
    ty: f32,
    min_safe_r: f32,
) -> (f32, f32) {
    let dx = tx - ux;
    let dy = ty - uy;
    let dist2 = dx * dx + dy * dy;
    if dist2 <= 1e-6 {
        return (0.0, 0.0);
    }
    let dist = dist2.sqrt();
    let ur2 = ux * ux + uy * uy;
    let tr2 = tx * tx + ty * ty;
    let ur = ur2.sqrt();
    let tr = tr2.sqrt();
    let need_ring_guard = min_safe_r > 0.0 && (tr >= min_safe_r || ur >= min_safe_r);
    if !need_ring_guard && (dist2 < 180.0 * 180.0 || ur2 < 90.0 * 90.0 || tr2 < 90.0 * 90.0) {
        return (dx / dist, dy / dist);
    }
    if ur < 1.0 {
        return (dx / dist, dy / dist);
    }
    let ut = uy.atan2(ux);
    let tt = ty.atan2(tx);
    let mut dtheta = tt - ut;
    while dtheta > std::f32::consts::PI {
        dtheta -= TAU;
    }
    while dtheta < -std::f32::consts::PI {
        dtheta += TAU;
    }
    if dtheta.abs() > 2.85 {
        dtheta = dtheta.abs();
    }
    let safe_arc_until_aligned = min_safe_r > 0.0 && tr < min_safe_r && dtheta.abs() > 0.18;
    if !need_ring_guard && dtheta.abs() < 0.04 {
        return (dx / dist, dy / dist);
    }
    let rx = ux / ur;
    let ry = uy / ur;
    let tx_hat = -ry;
    let ty_hat = rx;
    let eff_tr = if safe_arc_until_aligned {
        min_safe_r + 28.0
    } else {
        tr
    };
    let mut dr = eff_tr - ur;
    let arc = ((ur + eff_tr) * 0.5).max(min_safe_r) * dtheta;
    if (tr >= min_safe_r || safe_arc_until_aligned) && min_safe_r > 0.0 && ur < min_safe_r + 24.0 {
        let push_out = (min_safe_r + 32.0 - ur).max(arc.abs() * 0.45);
        dr = dr.max(push_out);
    }
    let vx = rx * dr + tx_hat * arc;
    let vy = ry * dr + ty_hat * arc;
    let len2 = vx * vx + vy * vy;
    if len2 > 1e-6 {
        let len = len2.sqrt();
        (vx / len, vy / len)
    } else {
        (dx / dist, dy / dist)
    }
}
