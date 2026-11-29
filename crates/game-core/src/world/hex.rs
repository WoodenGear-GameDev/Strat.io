use std::collections::HashSet;
use std::f32::consts::TAU;

use crate::types::PlayerId;

use super::World;

pub const HEX_SIZE: f32 = 34.0;
pub type TriCoord = (i32, i32, u8);

pub const HEX_EDGE_DIRS: [(i32, i32); 6] = [(1, 0), (0, 1), (-1, 1), (-1, 0), (0, -1), (1, -1)];

const SQRT3: f32 = 1.7320508;
const HEX_HALF_W: f32 = HEX_SIZE * (SQRT3 * 0.5);
const HEX_HALF_H: f32 = HEX_SIZE * 0.5;
const HEX_CORNERS: [(f32, f32); 6] = [
    (HEX_HALF_W, -HEX_HALF_H),
    (HEX_HALF_W, HEX_HALF_H),
    (0.0, HEX_SIZE),
    (-HEX_HALF_W, HEX_HALF_H),
    (-HEX_HALF_W, -HEX_HALF_H),
    (0.0, -HEX_SIZE),
];

pub fn is_large_building(kind: u8) -> bool {
    kind == 0 || kind == 2 || kind == 3 || kind == 5 || kind == 6
}

#[inline]
pub fn hex_to_rel(q: i32, r: i32) -> (f32, f32) {
    let qf = q as f32;
    let rf = r as f32;
    let x = HEX_SIZE * (SQRT3 * qf + (SQRT3 * 0.5) * rf);
    let y = HEX_SIZE * 1.5 * rf;
    (x, y)
}

#[inline]
pub fn rel_to_hex_round(x: f32, y: f32) -> (i32, i32) {
    let qf = ((SQRT3 / 3.0) * x - (1.0 / 3.0) * y) / HEX_SIZE;
    let rf = ((2.0 / 3.0) * y) / HEX_SIZE;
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
pub fn hex_vertex(q: i32, r: i32, i: u8) -> (f32, f32) {
    let (cx, cy) = hex_to_rel(q, r);
    let (ox, oy) = HEX_CORNERS[(i % 6) as usize];
    (cx + ox, cy + oy)
}

pub fn collect_rhombuses(open_hexes: &HashSet<(i32, i32)>) -> Vec<([TriCoord; 2], (f32, f32))> {
    let mut out = Vec::with_capacity(open_hexes.len() * 3);
    for &(q, r) in open_hexes {
        let (cx, cy) = hex_to_rel(q, r);
        for sector in 0..3_u8 {
            let s = sector * 2;
            let s_next = s + 1;
            let (ox1, oy1) = HEX_CORNERS[s_next as usize];
            out.push((
                [(q, r, s), (q, r, s_next)],
                (cx + ox1 * 0.5, cy + oy1 * 0.5),
            ));
        }
    }
    out
}

/// Returns `(hex_q, hex_r, occupied_triangles)` for a building at `(rel_x, rel_y)`.
pub fn building_triangles(kind: u8, rel_x: f32, rel_y: f32) -> (i32, i32, Vec<TriCoord>) {
    let (q, r) = rel_to_hex_round(rel_x, rel_y);
    if is_large_building(kind) {
        let tris = (0..6_u8).map(|s| (q, r, s)).collect();
        (q, r, tris)
    } else {
        let (cx, cy) = hex_to_rel(q, r);
        let mut best_sector = 0_u8;
        let mut best_d2 = f32::INFINITY;
        for sector in 0..3_u8 {
            let s_next = sector * 2 + 1;
            let (ox1, oy1) = HEX_CORNERS[s_next as usize];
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

pub fn hq_zone_radius(_base: f32, level: u8) -> f32 {
    match level {
        0 | 1 => 95.0,
        _ => 145.0,
    }
}

pub fn beacon_ext_radius(_level: u8) -> f32 {
    2.0 * HEX_SIZE * SQRT3
}

impl World {
    #[inline]
    pub fn node_hex_radius(&self) -> i32 {
        self.config
            .building_by_kind(5)
            .map(|c| c.effects.node_hex_radius)
            .filter(|&r| r > 0)
            .unwrap_or(1)
    }

    #[inline]
    pub fn node_trophy_cost(&self, existing_nodes: i32) -> f32 {
        self.config.node_trophy_cost(existing_nodes)
    }

    #[inline]
    pub fn engine_trophy_cost(&self, existing_engines: i32) -> f32 {
        self.config.engine_trophy_cost(existing_engines)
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
    pub(super) fn ring_for_radius(&self, r: f32) -> u8 {
        Self::ring_for_radius_with(r, self.config.world.ring1_radius, self.config.world.ring2_radius)
    }

    /// Minimum allowed radius for an HQ level (outward mass gravity pushes Lv2/Lv3 out of inner rings).
    #[inline]
    pub fn min_radius_for_hq(&self, hq_lvl: u8, zone_radius: f32) -> f32 {
        match hq_lvl {
            0 | 1 => 0.0,
            2 => (self.config.world.ring1_radius + zone_radius + 60.0)
                .min(self.config.world.map_radius - zone_radius),
            _ => (self.config.world.ring2_radius + zone_radius + 60.0)
                .min(self.config.world.map_radius - zone_radius),
        }
    }

    #[inline]
    pub fn base_vision_radius(&self, player_id: PlayerId, zone_radius: f32) -> f32 {
        let turrets = self
            .buildings
            .iter()
            .filter(|b| b.owner_id == player_id && b.kind == 2 && b.hp > 0)
            .count() as f32;
        let bonus = (turrets * self.config.world.turret_vision_per_turret)
            .min(self.config.world.turret_vision_cap);
        zone_radius + 360.0 + bonus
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
        // Prevent flip-flopping between +pi and -pi when target is nearly opposite across the arena
        if dtheta.abs() > 2.85 {
            dtheta = dtheta.abs();
        }
        // If target is inside a lower ring but we are still far angularly, stay on the safe ring arc first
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
        if (tr >= min_safe_r || safe_arc_until_aligned) && min_safe_r > 0.0 && ur < min_safe_r + 24.0
        {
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

    pub(super) fn has_vision_at(&self, player_id: PlayerId, tx: f32, ty: f32) -> bool {
        if let Some(z) = self.zones.get(&player_id) {
            let dx = tx - z.x;
            let dy = ty - z.y;
            let r = self.base_vision_radius(player_id, z.radius);
            if dx * dx + dy * dy <= r * r {
                return true;
            }
            for b in &self.buildings {
                if b.owner_id == player_id && b.kind == 5 && b.hp > 0 {
                    let vr = beacon_ext_radius(b.level) + 220.0;
                    let bdx = tx - (z.x + b.rel_x);
                    let bdy = ty - (z.y + b.rel_y);
                    if bdx * bdx + bdy * bdy <= vr * vr {
                        return true;
                    }
                }
            }
        }
        const UNIT_VR2: f32 = 290.0 * 290.0;
        for u in &self.units {
            if u.owner_id == player_id && u.hp > 0 {
                let dx = tx - u.x;
                let dy = ty - u.y;
                if dx * dx + dy * dy <= UNIT_VR2 {
                    return true;
                }
            }
        }
        false
    }

    /// Equilibrium radius: Ring 1 (center 0..ring1_r), Ring 2 (middle), Ring 3 (outer ring2_r..map_r).
    pub fn equilibrium_radius(&self, player_id: PlayerId) -> f32 {
        let hq_lvl = self.hq_level_of(player_id);
        let ring1_r = self.config.world.ring1_radius;
        let ring2_r = self.config.world.ring2_radius;
        let map_r = self.config.world.map_radius;
        match hq_lvl {
            0 | 1 => ring1_r * 0.5,
            2 => (ring1_r + ring2_r) * 0.5,
            _ => (ring2_r + map_r) * 0.5,
        }
    }
}
