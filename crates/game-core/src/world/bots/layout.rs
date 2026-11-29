use crate::metrics::BotProfileId;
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
    /// - Nodes (kind 5) on outer hexes: forward combat wing for TurretDropper,
    ///   rear/flank eco-factory wing for SwarmSiege & TempoHybrid.
    pub(super) fn solve_hex_slot(
        &mut self,
        pid: PlayerId,
        build_kind: u8,
        view: &BotView,
        profile: &BotProfile,
    ) -> Option<(f32, f32)> {
        let _ = self.ensure_base_grid(pid);
        let cache = self.base_grid_cache.get(&pid)?;

        // Nearest visible non-hive enemy direction (for forward vs rear wing placement)
        let nearest_enemy_dir: Option<(f32, f32)> = view
            .visible_zones
            .iter()
            .filter(|&&(_, _, _, _, is_hive, _)| !is_hive)
            .map(|&(_, ex, ey, _, _, _)| {
                let dx = ex - view.own_zone.x;
                let dy = ey - view.own_zone.y;
                (dx, dy, dx * dx + dy * dy)
            })
            .min_by(|a, b| a.2.total_cmp(&b.2))
            .and_then(|(dx, dy, d2)| {
                let d = d2.sqrt();
                (d > 1.0).then_some((dx / d, dy / d))
            });

        let own_r = view.own_zone.x.hypot(view.own_zone.y).max(1.0);
        let out_ux = view.own_zone.x / own_r;
        let out_uy = view.own_zone.y / own_r;

        let hex_size = self.config.world.hex_size;
        if is_large_building(build_kind) {
            let mut best: Option<((f32, f32), f32)> = None;
            for &(q, r) in &cache.free_hexes {
                let (cx, cy) = hex_to_rel(q, r, hex_size);
                // Ruin filter (ruin_block_sec = 3s): skip hexes occupied by own active ruins
                if view
                    .own_ruins
                    .iter()
                    .any(|&(rx, ry)| (cx - rx).hypot(cy - ry) < 28.0)
                {
                    continue;
                }
                let dist_hq = cx.hypot(cy);
                let score = match build_kind {
                    2 => {
                        // Turrets: outer perimeter + spread apart; TempoHybrid strongly prioritizes outer shell
                        let min_t_dist = view
                            .own_buildings
                            .iter()
                            .filter(|b| b.kind == 2)
                            .map(|b| (cx - b.rel_x).hypot(cy - b.rel_y))
                            .fold(150.0_f32, f32::min);
                        let outer_w = if profile.id == BotProfileId::TempoHybrid {
                            1.45
                        } else {
                            0.85
                        };
                        dist_hq * outer_w + min_t_dist * 0.45
                    }
                    5 => {
                        // Nodes: outer hexes, spread apart from existing nodes
                        let min_n_dist = view
                            .own_buildings
                            .iter()
                            .filter(|b| b.kind == 5)
                            .map(|b| (cx - b.rel_x).hypot(cy - b.rel_y))
                            .fold(200.0_f32, f32::min);
                        let near_turrets = view
                            .own_buildings
                            .iter()
                            .filter(|b| b.kind == 2 && (cx - b.rel_x).hypot(cy - b.rel_y) <= 105.0)
                            .count() as f32;
                        let dir_x = if dist_hq > 1.0 { cx / dist_hq } else { 0.0 };
                        let dir_y = if dist_hq > 1.0 { cy / dist_hq } else { 0.0 };
                        // Outward bias keeps Ring 3 node wings from poking toward Ring 2 border
                        let outward_dot = dir_x * out_ux + dir_y * out_uy;
                        let wing_bias = match profile.id {
                            BotProfileId::TurretDropper => {
                                // Forward combat wing with strong turret guard at base of node
                                let enemy_align = nearest_enemy_dir
                                    .map(|(ex, ey)| (dir_x * ex + dir_y * ey) * 70.0)
                                    .unwrap_or(0.0);
                                near_turrets * 90.0 + enemy_align + outward_dot * 25.0
                            }
                            BotProfileId::SwarmSiege | BotProfileId::TempoHybrid => {
                                // Rear/flank eco & factory wing away from enemy front
                                let rear_align = nearest_enemy_dir
                                    .map(|(ex, ey)| -(dir_x * ex + dir_y * ey) * 65.0)
                                    .unwrap_or(0.0);
                                near_turrets * 45.0 + rear_align + outward_dot * 55.0
                            }
                            _ => near_turrets * 65.0 + outward_dot * 40.0,
                        };
                        dist_hq * 1.25 + min_n_dist.min(180.0) + wing_bias
                    }
                    6 => {
                        // Engines: strictly inner protected ring (r = 1, dist ~58 px) behind outer turrets
                        let near_turrets = view
                            .own_buildings
                            .iter()
                            .filter(|b| b.kind == 2 && (cx - b.rel_x).hypot(cy - b.rel_y) <= 115.0)
                            .count() as f32;
                        let dir_x = if dist_hq > 1.0 { cx / dist_hq } else { 0.0 };
                        let dir_y = if dist_hq > 1.0 { cy / dist_hq } else { 0.0 };
                        let rear_align = nearest_enemy_dir
                            .map(|(ex, ey)| -(dir_x * ex + dir_y * ey) * 55.0)
                            .unwrap_or(0.0);
                        -((dist_hq - 58.0).abs()) * 2.2 + near_turrets * 65.0 + rear_align
                    }
                    _ => {
                        // Barracks: TempoHybrid tucks fragile factories into inner ring behind outer turrets
                        if profile.id == BotProfileId::TempoHybrid {
                            -((dist_hq - 58.0).abs()) * 1.5
                        } else {
                            let ideal_r = if view.hq_lvl >= 2 { 85.0 } else { 60.0 };
                            -((dist_hq - ideal_r).abs())
                        }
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
                // Ruin filter: skip rhombuses blocked by own active ruins
                if view
                    .own_ruins
                    .iter()
                    .any(|&(rx, ry)| (mx - rx).hypot(my - ry) < 22.0)
                {
                    continue;
                }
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
            let desired_utype = if profile.scout_barrack_only {
                // TurretDropper: upgrade 1st barrack to Lv2 on HQ Lv1 and train Archers (265 px) for R1 Beacons & orbs
                if b.level >= 2 { 1_u8 } else { 0_u8 }
            } else if profile.prefer_node_snipe {
                // NodeSniper: Archers on Lv1 to exit Ring 1 cleanly; Raider-heavy surgical strikes on Lv2-3
                if view.hq_lvl <= 1 {
                    if b.level >= 2 { 1_u8 } else { 0_u8 }
                } else {
                    match b.level {
                        3.. => [0_u8, 0, 1, 0][slot],
                        2 => [0_u8, 1, 0, 0][slot],
                        _ => 0,
                    }
                }
            } else if profile.turret_share == 0.0 {
                // SwarmSiege: Archers vs Lv1-Lv2 turrets/Hives/Beacons, Titans + Archers in Lv3 endgame
                match b.level {
                    3.. => [2_u8, 1, 2, 1][slot],
                    2 => [1_u8, 1, 1, 0][slot],
                    _ => 0,
                }
            } else if profile.id == BotProfileId::TempoHybrid {
                // TempoHybrid: Archer-heavy (265 px) in midgame & siege to outrange Lv1-Lv2 turrets (230/255 px)
                match b.level {
                    3.. => [1_u8, 2, 1, 1][slot],
                    2 => [1_u8, 1, 1, 0][slot],
                    _ => 0,
                }
            } else {
                // BorderBully / Opportunist / GreedyTurtle: 1st Lv2 barrack always Archers
                match b.level {
                    3.. => [1_u8, 2, 0, 1][slot],
                    2 => [1_u8, 1, 0, 1][slot],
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
