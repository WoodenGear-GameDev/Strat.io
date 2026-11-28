use crate::protocol::ClientMessage;
use crate::types::PlayerId;

use super::super::hex::{hex_to_rel, is_large_building};
use super::super::World;
use super::memory::BotView;
use super::profiles::BotProfile;

impl World {
    /// BFS-aware hex layout solver:
    /// - Generators (kind 1) in inner/core rhombuses (3 per hex)
    /// - Barracks (kind 3) in middle ring
    /// - Turrets (kind 2) on outer perimeter with spacing
    /// - Nodes (kind 5) on outer hexes adjacent to turrets so chokepoints aren't trivially BFS-sniped
    pub(super) fn solve_hex_slot(
        &mut self,
        pid: PlayerId,
        build_kind: u8,
        view: &BotView,
    ) -> Option<(f32, f32)> {
        let _ = self.ensure_base_grid(pid);
        let cache = self.base_grid_cache.get(&pid)?;

        if is_large_building(build_kind) {
            let mut best: Option<((f32, f32), f32)> = None;
            for &(q, r) in &cache.free_hexes {
                let (cx, cy) = hex_to_rel(q, r);
                let dist_hq = cx.hypot(cy);
                let score = match build_kind {
                    2 => {
                        // Turrets: outer perimeter + spread apart from other turrets
                        let min_t_dist = view
                            .own_buildings
                            .iter()
                            .filter(|b| b.kind == 2)
                            .map(|b| (cx - b.rel_x).hypot(cy - b.rel_y))
                            .fold(150.0_f32, f32::min);
                        dist_hq * 0.85 + min_t_dist * 0.45
                    }
                    5 => {
                        // Nodes: outer hexes, prefer having a nearby turret guarding the chokepoint
                        let min_n_dist = view
                            .own_buildings
                            .iter()
                            .filter(|b| b.kind == 5)
                            .map(|b| (cx - b.rel_x).hypot(cy - b.rel_y))
                            .fold(200.0_f32, f32::min);
                        let turret_guard_bonus = view
                            .own_buildings
                            .iter()
                            .filter(|b| b.kind == 2)
                            .any(|b| (cx - b.rel_x).hypot(cy - b.rel_y) <= 95.0)
                            .then_some(120.0_f32)
                            .unwrap_or(0.0);
                        dist_hq * 1.2 + min_n_dist.min(180.0) + turret_guard_bonus
                    }
                    _ => {
                        // Barracks: middle ring (protected behind turrets, outside inner gen core)
                        let ideal_r = if view.hq_lvl >= 2 { 85.0 } else { 60.0 };
                        -((dist_hq - ideal_r).abs())
                    }
                };
                if best.as_ref().is_none_or(|&(_, bs)| score > bs) {
                    best = Some(((cx, cy), score));
                }
            }
            best.map(|(pos, _)| pos)
        } else {
            // Generators: pack 3 rhombuses per inner hex to preserve large hex slots
            let mut best: Option<((f32, f32), f32)> = None;
            for &(tris, (mx, my)) in &cache.free_rhombuses {
                let dist_hq = mx.hypot(my);
                let mut shared_hex_bonus = 0.0_f32;
                for (hq_q, hq_r, _) in tris {
                    if (0..6_u8).any(|s| cache.occupied_tris.contains(&(hq_q, hq_r, s))) {
                        shared_hex_bonus += 70.0;
                    }
                }
                let score = shared_hex_bonus - dist_hq * 0.25;
                if best.as_ref().is_none_or(|&(_, bs)| score > bs) {
                    best = Some(((mx, my), score));
                }
            }
            best.map(|(pos, _)| pos)
        }
    }

    /// Context-aware barrack unit selector (returns at most 1 command per cycle to respect human APM).
    pub(super) fn pick_barrack_unit_config_cmd(
        view: &BotView,
        profile: &BotProfile,
    ) -> Option<ClientMessage> {
        let mut barrack_idx = 0_usize;
        for b in &view.own_buildings {
            if b.kind != 3 {
                continue;
            }
            let slot = barrack_idx % 4;
            barrack_idx += 1;
            let desired_utype = if profile.prefer_node_snipe {
                // NodeSniper: Raider-heavy for +30% vs Generators & fast surgical strikes
                match b.level {
                    3.. => [0_u8, 0, 1, 0][slot],
                    2 => [0_u8, 1, 0, 0][slot],
                    _ => 0,
                }
            } else if profile.turret_share == 0.0 {
                // SwarmSiege: Archers vs Lv1-Lv2 turrets, Titans + Archers in Lv3 endgame
                match b.level {
                    3.. => [2_u8, 1, 2, 1][slot],
                    2 => [1_u8, 1, 0, 1][slot],
                    _ => 0,
                }
            } else {
                // Hybrid / BorderBully / Opportunist / GreedyTurtle
                match b.level {
                    3.. => [1_u8, 2, 0, 1][slot],
                    2 => [1_u8, 0, 1, 0][slot],
                    _ => 0,
                }
            };
            let cur_utype = (b.meta >> 2) & 0x07;
            if cur_utype != desired_utype {
                let paused_bit = b.meta & 0x01;
                return Some(ClientMessage::ConfigureBuilding {
                    building_id: b.id,
                    meta: paused_bit | (desired_utype << 2),
                });
            }
        }
        None
    }
}
