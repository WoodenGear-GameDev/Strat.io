use std::collections::{HashMap, HashSet, VecDeque};

use crate::types::{Building, EntityId, PlayerId};

use super::hex::{
    building_triangles, collect_rhombuses, core_hex_radius, hex_to_rel, hex_vertex,
    insert_hex_disk, is_large_building, rel_to_hex_round, tri_neighbors, TriCoord, HEX_EDGE_DIRS,
};
use super::{BaseGridCache, World};

fn circle_from_2(a: (f32, f32), b: (f32, f32)) -> (f32, f32, f32) {
    let cx = (a.0 + b.0) * 0.5;
    let cy = (a.1 + b.1) * 0.5;
    let r = (a.0 - cx).hypot(a.1 - cy);
    (cx, cy, r)
}

fn circle_from_3(a: (f32, f32), b: (f32, f32), c: (f32, f32)) -> Option<(f32, f32, f32)> {
    let d = 2.0 * (a.0 * (b.1 - c.1) + b.0 * (c.1 - a.1) + c.0 * (a.1 - b.1));
    if d.abs() < 1e-4 {
        return None;
    }
    let a2 = a.0 * a.0 + a.1 * a.1;
    let b2 = b.0 * b.0 + b.1 * b.1;
    let c2 = c.0 * c.0 + c.1 * c.1;
    let ux = (a2 * (b.1 - c.1) + b2 * (c.1 - a.1) + c2 * (a.1 - b.1)) / d;
    let uy = (a2 * (c.0 - b.0) + b2 * (a.0 - c.0) + c2 * (b.0 - a.0)) / d;
    let r = (a.0 - ux).hypot(a.1 - uy);
    Some((ux, uy, r))
}

/// Exact smallest enclosing circle of a 2D point set (incremental Welzl-style).
fn min_enclosing_circle(pts: &[(f32, f32)]) -> (f32, f32, f32) {
    if pts.is_empty() {
        return (0.0, 0.0, 0.0);
    }
    let mut c = (pts[0].0, pts[0].1, 0.0_f32);
    const EPS: f32 = 1e-3;
    for i in 1..pts.len() {
        let p = pts[i];
        if (p.0 - c.0).hypot(p.1 - c.1) <= c.2 + EPS {
            continue;
        }
        c = (p.0, p.1, 0.0);
        for j in 0..i {
            let q = pts[j];
            if (q.0 - c.0).hypot(q.1 - c.1) <= c.2 + EPS {
                continue;
            }
            c = circle_from_2(p, q);
            for k in 0..j {
                let r = pts[k];
                if (r.0 - c.0).hypot(r.1 - c.1) <= c.2 + EPS {
                    continue;
                }
                if let Some(c3) = circle_from_3(p, q, r) {
                    c = c3;
                } else {
                    let c_pr = circle_from_2(p, r);
                    let c_qr = circle_from_2(q, r);
                    c = if c_pr.2 >= c_qr.2 { c_pr } else { c_qr };
                }
            }
        }
    }
    c
}

fn compute_open_hexes_geometry(
    open_hexes: &HashSet<(i32, i32)>,
    hex_size: f32,
) -> ((f32, f32), f32, f32) {
    let mut seen: HashSet<(i32, i32)> = HashSet::with_capacity(open_hexes.len() * 3);
    let mut pts: Vec<(f32, f32)> = Vec::with_capacity(open_hexes.len() * 3);
    for &(q, r) in open_hexes {
        for (edge_idx, &(dq, dr)) in HEX_EDGE_DIRS.iter().enumerate() {
            if open_hexes.contains(&(q + dq, r + dr)) {
                continue;
            }
            let c0 = edge_idx as u8;
            let c1 = ((edge_idx + 1) % 6) as u8;
            for corner in [c0, c1] {
                let (vx, vy) = hex_vertex(q, r, corner, hex_size);
                let key = ((vx * 2.0).round() as i32, (vy * 2.0).round() as i32);
                if seen.insert(key) {
                    pts.push((vx, vy));
                }
            }
        }
    }
    let (cx, cy, rad) = min_enclosing_circle(&pts);
    let avg_r = if pts.is_empty() {
        0.0
    } else {
        pts.iter().map(|&(vx, vy)| vx.hypot(vy)).sum::<f32>() / (pts.len() as f32)
    };
    // Clean tiny floating-point drift on symmetric bases
    let cx = if cx.abs() < 0.05 { 0.0 } else { cx };
    let cy = if cy.abs() < 0.05 { 0.0 } else { cy };
    ((cx, cy), rad, avg_r)
}

impl World {

    pub(super) fn collect_player_open_large_hexes(&self, player_id: PlayerId) -> HashSet<(i32, i32)> {
        let mut open = HashSet::new();
        let hq_lvl = self.hq_level_of(player_id);
        insert_hex_disk(0, 0, core_hex_radius(hq_lvl), &mut open);

        let is_hive = self.players.get(&player_id).is_some_and(|p| p.is_hive);
        if hq_lvl >= 3 || is_hive {
            let node_r = self.node_hex_radius();
            let hex_size = self.config.world.hex_size;
            for b in &self.buildings {
                if b.owner_id == player_id && b.kind == 5 && b.hp > 0 {
                    let (cq, cr) = rel_to_hex_round(b.rel_x, b.rel_y, hex_size);
                    insert_hex_disk(cq, cr, node_r, &mut open);
                }
            }
        }
        open
    }

    pub(super) fn collect_player_occupied_tris(&self, player_id: PlayerId) -> HashSet<TriCoord> {
        let mut occupied = HashSet::new();
        let hex_size = self.config.world.hex_size;
        for b in &self.buildings {
            if b.owner_id != player_id || b.hp == 0 {
                continue;
            }
            let (_, _, tris) = building_triangles(b.kind, b.rel_x, b.rel_y, hex_size);
            for t in tris {
                occupied.insert(t);
            }
        }
        occupied
    }

    pub(super) fn collect_player_blocked_tris(&self, player_id: PlayerId) -> HashSet<TriCoord> {
        let mut blocked = HashSet::new();
        let hex_size = self.config.world.hex_size;
        for b in &self.buildings {
            if b.owner_id != player_id || (b.hp == 0 && b.ruin_left <= 0.0) {
                continue;
            }
            let (_, _, tris) = building_triangles(b.kind, b.rel_x, b.rel_y, hex_size);
            for t in tris {
                blocked.insert(t);
            }
        }
        blocked
    }

    pub(super) fn ensure_base_grid(&mut self, player_id: PlayerId) -> &BaseGridCache {
        if !self.base_grid_cache.contains_key(&player_id) {
            let hex_size = self.config.world.hex_size;
            let open_hexes = self.collect_player_open_large_hexes(player_id);
            let rhombuses = collect_rhombuses(&open_hexes, hex_size);
            let occupied_tris = self.collect_player_occupied_tris(player_id);
            let blocked_tris = self.collect_player_blocked_tris(player_id);
            let mut free_hexes: Vec<(i32, i32)> = open_hexes
                .iter()
                .copied()
                .filter(|&(q, r)| {
                    !(0..6_u8).any(|s| blocked_tris.contains(&(q, r, s)))
                        && (0..6_u8).any(|s| {
                            tri_neighbors((q, r, s))
                                .iter()
                                .any(|n| occupied_tris.contains(n))
                        })
                })
                .collect();
            free_hexes.sort_unstable();
            let mut free_rhombuses: Vec<([TriCoord; 2], (f32, f32))> = rhombuses
                .iter()
                .copied()
                .filter(|&(tris, _)| {
                    !blocked_tris.contains(&tris[0])
                        && !blocked_tris.contains(&tris[1])
                        && tris.iter().any(|&t| {
                            tri_neighbors(t)
                                .iter()
                                .any(|n| occupied_tris.contains(n))
                        })
                })
                .collect();
            free_rhombuses.sort_unstable_by_key(|&(tris, _)| tris);
            let (base_center_rel, base_radius, base_avg_radius_from_hq) =
                compute_open_hexes_geometry(&open_hexes, hex_size);
            self.base_grid_cache.insert(
                player_id,
                BaseGridCache {
                    occupied_tris,
                    free_hexes,
                    free_rhombuses,
                    base_center_rel,
                    base_radius,
                    base_avg_radius_from_hq,
                },
            );
        }
        self.base_grid_cache
            .get(&player_id)
            .expect("base_grid_cache just populated")
    }

    /// World-space bounding circle `(cx, cy, radius)` enclosing the player's entire base
    /// (HQ core hexes + all live Node extensions).
    pub fn base_bounding_circle(&mut self, player_id: PlayerId) -> Option<(f32, f32, f32)> {
        let (zx, zy, zrad) = {
            let z = self.zones.get(&player_id)?;
            (z.x, z.y, z.radius)
        };
        let cache = self.ensure_base_grid(player_id);
        Some((
            zx + cache.base_center_rel.0,
            zy + cache.base_center_rel.1,
            cache.base_radius.max(zrad),
        ))
    }

    /// Average distance from the HQ `(0, 0)` to the outer perimeter vertices of the player's base.
    pub fn base_avg_radius_from_hq(&mut self, player_id: PlayerId) -> f32 {
        let fallback = self.zones.get(&player_id).map(|z| z.radius).unwrap_or(95.0);
        let avg = self.ensure_base_grid(player_id).base_avg_radius_from_hq;
        if avg > 10.0 {
            avg
        } else {
            fallback
        }
    }

    pub(super) fn find_valid_placement(
        &mut self,
        player_id: PlayerId,
        building_kind: u8,
        rel_x: f32,
        rel_y: f32,
        max_dist: f32,
    ) -> Option<(f32, f32)> {
        if building_kind == 0 {
            return None;
        }
        let hex_size = self.config.world.hex_size;
        let cache = self.ensure_base_grid(player_id);

        let mut best: Option<(f32, f32)> = None;
        let mut best_d2 = max_dist * max_dist;

        if is_large_building(building_kind) {
            for &(q, r) in &cache.free_hexes {
                let (cx, cy) = hex_to_rel(q, r, hex_size);
                let dx = cx - rel_x;
                let dy = cy - rel_y;
                let d2 = dx * dx + dy * dy;
                if d2 <= best_d2 {
                    best_d2 = d2;
                    best = Some((cx, cy));
                }
            }
        } else {
            for &(_, (mx, my)) in &cache.free_rhombuses {
                let dx = mx - rel_x;
                let dy = my - rel_y;
                let d2 = dx * dx + dy * dy;
                if d2 <= best_d2 {
                    best_d2 = d2;
                    best = Some((mx, my));
                }
            }
        }
        best
    }

    /// Iterative fixed-point BFS over built buildings via shared triangle edges to HQ `(0,0)`
    /// combined with support-field check (HQ disk or any living Node's hex disk).
    /// Returns all detached buildings that were removed.
    pub(super) fn prune_orphaned_buildings(
        &mut self,
        player_id: PlayerId,
        leave_ruins: bool,
    ) -> Vec<Building> {
        if !self.zones.contains_key(&player_id) {
            return Vec::new();
        }
        let hq_lvl = self.hq_level_of(player_id);
        let core_r = core_hex_radius(hq_lvl);
        let node_r = self.node_hex_radius();

        struct NodeInfo {
            id: EntityId,
            kind: u8,
            hex: (i32, i32),
            tris: Vec<TriCoord>,
        }

        let hex_size = self.config.world.hex_size;
        let mut nodes: Vec<NodeInfo> = Vec::new();
        let mut hq_local_idx: Option<usize> = None;
        for b in &self.buildings {
            if b.owner_id != player_id || b.hp == 0 {
                continue;
            }
            let (q, r, tris) = building_triangles(b.kind, b.rel_x, b.rel_y, hex_size);
            let local_idx = nodes.len();
            if b.kind == 0 {
                hq_local_idx = Some(local_idx);
            }
            nodes.push(NodeInfo {
                id: b.id,
                kind: b.kind,
                hex: (q, r),
                tris,
            });
        }

        let Some(hq_idx) = hq_local_idx else {
            return Vec::new();
        };

        let mut tri_to_node: HashMap<TriCoord, usize> = HashMap::with_capacity(nodes.len() * 4);
        for (i, n) in nodes.iter().enumerate() {
            for &t in &n.tris {
                tri_to_node.insert(t, i);
            }
        }

        let mut alive = vec![true; nodes.len()];
        let mut supported_hexes: HashSet<(i32, i32)> = HashSet::new();
        let mut queue: VecDeque<usize> = VecDeque::new();

        loop {
            supported_hexes.clear();
            insert_hex_disk(0, 0, core_r, &mut supported_hexes);
            let is_hive = self.players.get(&player_id).is_some_and(|p| p.is_hive);
            if hq_lvl >= 3 || is_hive {
                for (i, n) in nodes.iter().enumerate() {
                    if alive[i] && n.kind == 5 {
                        insert_hex_disk(n.hex.0, n.hex.1, node_r, &mut supported_hexes);
                    }
                }
            }

            let mut visited = vec![false; nodes.len()];
            queue.clear();
            visited[hq_idx] = true;
            queue.push_back(hq_idx);

            while let Some(u) = queue.pop_front() {
                for &t in &nodes[u].tris {
                    for nt in tri_neighbors(t) {
                        if let Some(&v) = tri_to_node.get(&nt) {
                            if alive[v] && !visited[v] && supported_hexes.contains(&nodes[v].hex) {
                                visited[v] = true;
                                queue.push_back(v);
                            }
                        }
                    }
                }
            }

            let mut changed = false;
            for i in 0..nodes.len() {
                if alive[i] && !visited[i] {
                    alive[i] = false;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }

        let dead_ids: HashSet<EntityId> = nodes
            .iter()
            .enumerate()
            .filter(|&(i, n)| !alive[i] && n.kind != 0)
            .map(|(_, n)| n.id)
            .collect();

        let ruin_block_sec = self.config.world.ruin_block_sec.max(0.0);
        let mut detached = Vec::new();
        if !dead_ids.is_empty() {
            let mut i = 0;
            while i < self.buildings.len() {
                if self.buildings[i].owner_id == player_id
                    && dead_ids.contains(&self.buildings[i].id)
                {
                    if leave_ruins && ruin_block_sec > 0.0 {
                        let snapshot = self.buildings[i].clone();
                        let b = &mut self.buildings[i];
                        b.hp = 0;
                        b.ruin_left = ruin_block_sec;
                        b.repair_left_sec = 0.0;
                        b.repair_total_sec = 0.0;
                        b.repair_hp_left = 0;
                        b.repair_hp_accum = 0.0;
                        detached.push(snapshot);
                        i += 1;
                    } else {
                        detached.push(self.buildings.swap_remove(i));
                    }
                } else {
                    i += 1;
                }
            }
        }

        self.recompute_unit_cap(player_id);
        self.invalidate_base_grid(player_id);
        detached
    }
}
