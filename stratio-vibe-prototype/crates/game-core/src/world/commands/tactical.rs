use serde_json::json;

use crate::types::{ArmyMode, PendingTeleport, PlayerId, SquadOrder};

use super::super::World;

impl World {
    pub(super) fn cmd_army_command(
        &mut self,
        player_id: PlayerId,
        squad: u8,
        mode: u8,
        target_x: f32,
        target_y: f32,
    ) -> Option<u8> {
        if !target_x.is_finite() || !target_y.is_finite() {
            return None;
        }
        let caller_is_bot = self
            .players
            .get(&player_id)
            .is_some_and(|p| p.is_bot && !p.is_hive);
        if self.metrics_enabled && caller_is_bot && (mode == 0 || mode == 1) {
            self.metrics.bot_squad_cmd_switches += 1;
            if mode == 1 && self.point_targets_shielded_enemy(player_id, target_x, target_y, 0) {
                self.metrics.shielded_attack_attempts += 1;
            }
        }
        if mode == 2 {
            if let Some(player) = self.players.get_mut(&player_id) {
                if !player.is_hive {
                    // Single-squad mode for all non-Hive players & bots: toggle auto-reinforce for squad 1 on/off
                    player.reinforce_squad = if squad == 0 || player.reinforce_squad.is_some() {
                        None
                    } else {
                        Some(1)
                    };
                } else if squad == 0 || player.reinforce_squad == Some(squad) {
                    player.reinforce_squad = None;
                } else if player.squads.contains_key(&squad) {
                    player.reinforce_squad = Some(squad);
                }
            }
            return None;
        }
        if let Some(m) = ArmyMode::from_u8(mode) {
            let is_single_squad_player = self
                .players
                .get(&player_id)
                .is_some_and(|p| !p.is_hive);
            let (outside_zone, in_base_vision, zone_ring) = self
                .zones
                .get(&player_id)
                .map(|z| {
                    let d = (target_x - z.x).hypot(target_y - z.y);
                    (
                        d > z.radius,
                        d <= z.radius + self.config.world.base_vision_extra,
                        self.ring_for_radius(z.x.hypot(z.y)),
                    )
                })
                .unwrap_or((false, false, 1));
            let mut changed = false;
            let mut is_bot = false;
            let mut assigned_squad: Option<u8> = None;

            if is_single_squad_player {
                // Single-squad player control: Defend recalls via button; Rally orders combat squad anywhere.
                if m == ArmyMode::Defend {
                    if let Some(player) = self.players.get_mut(&player_id) {
                        is_bot = player.is_bot;
                        if !player.squads.is_empty() || player.base_rally.is_some() || player.army_mode != ArmyMode::Defend {
                            changed = true;
                        }
                        player.squads.clear();
                        player.base_rally = None;
                        player.army_mode = ArmyMode::Defend;
                    }
                    for u in &mut self.units {
                        if u.owner_id == player_id && u.hp > 0 && u.squad != 0 {
                            u.squad = 0;
                            u.target_id = 0;
                        }
                    }
                } else {
                    let has_squad_1 = self
                        .units
                        .iter()
                        .any(|u| u.owner_id == player_id && u.hp > 0 && u.squad == 1);
                    let has_any_unit = has_squad_1
                        || self
                            .units
                            .iter()
                            .any(|u| u.owner_id == player_id && u.hp > 0);
                    if has_any_unit {
                        // squad == 0 (dispatched from Base) or no active combat drones yet -> commit all drones to squad 1.
                        // squad == 1 when squad 1 already exists -> retarget ONLY squad 1 (keep base garrison when reinforce is OFF).
                        let pull_base_garrison = squad == 0 || !has_squad_1;
                        if let Some(player) = self.players.get_mut(&player_id) {
                            is_bot = player.is_bot;
                            changed = true;
                            player.army_mode = ArmyMode::Rally;
                            player.rally_x = target_x;
                            player.rally_y = target_y;
                            player.base_rally = None;
                            player.next_squad_id = 1;
                            player.squads.clear();
                            player.squads.insert(
                                1,
                                SquadOrder {
                                    target_x,
                                    target_y,
                                    focus_building_id: 0,
                                    target_owner_id: 0,
                                },
                            );
                        }
                        for u in &mut self.units {
                            if u.owner_id == player_id && u.hp > 0 {
                                if pull_base_garrison || u.squad == 1 {
                                    u.squad = 1;
                                    u.target_id = 0;
                                }
                            }
                        }
                    }
                }
            } else if m == ArmyMode::Defend {
                if let Some(player) = self.players.get_mut(&player_id) {
                    is_bot = player.is_bot;
                    if squad == 0 {
                        if player.base_rally.is_some() || player.army_mode != ArmyMode::Defend {
                            changed = true;
                        }
                        player.base_rally = None;
                        if player.squads.is_empty() {
                            player.army_mode = ArmyMode::Defend;
                        }
                    } else if player.squads.remove(&squad).is_some() {
                        if player.reinforce_squad == Some(squad) {
                            player.reinforce_squad = None;
                        }
                        changed = true;
                    }
                }
                if squad > 0 {
                    for u in &mut self.units {
                        if u.owner_id == player_id && u.squad == squad {
                            u.squad = 0;
                        }
                    }
                }
            } else if squad == 0 {
                let has_base_units = self
                    .units
                    .iter()
                    .any(|u| u.owner_id == player_id && u.hp > 0 && u.squad == 0);
                if has_base_units {
                    if in_base_vision {
                        if let Some(player) = self.players.get_mut(&player_id) {
                            is_bot = player.is_bot;
                            changed = true;
                            player.army_mode = ArmyMode::Rally;
                            player.rally_x = target_x;
                            player.rally_y = target_y;
                            player.base_rally = if outside_zone {
                                Some(SquadOrder {
                                    target_x,
                                    target_y,
                                    focus_building_id: 0,
                                    target_owner_id: 0,
                                })
                            } else {
                                None
                            };
                        }
                    } else {
                        if let Some(player) = self.players.get_mut(&player_id) {
                            is_bot = player.is_bot;
                            changed = player.army_mode != ArmyMode::Rally;
                            player.army_mode = ArmyMode::Rally;
                            player.rally_x = target_x;
                            player.rally_y = target_y;
                            player.base_rally = None;
                            let new_id = (1..=5_u8)
                                .find(|id| !player.squads.contains_key(id))
                                .unwrap_or_else(|| *player.squads.keys().min().unwrap_or(&1));
                            player.next_squad_id = new_id;
                            player.squads.insert(
                                new_id,
                                SquadOrder {
                                    target_x,
                                    target_y,
                                    focus_building_id: 0,
                                    target_owner_id: 0,
                                },
                            );
                            assigned_squad = Some(new_id);
                        }
                        if let Some(sid) = assigned_squad {
                            for u in &mut self.units {
                                if u.owner_id == player_id && u.hp > 0 && u.squad == 0 {
                                    u.squad = sid;
                                    u.target_id = 0;
                                }
                            }
                        }
                    }
                }
            } else {
                let has_squad_units = self
                    .units
                    .iter()
                    .any(|u| u.owner_id == player_id && u.hp > 0 && u.squad == squad);
                if has_squad_units {
                    if let Some(player) = self.players.get_mut(&player_id) {
                        is_bot = player.is_bot;
                        changed = true;
                        player.army_mode = ArmyMode::Rally;
                        player.rally_x = target_x;
                        player.rally_y = target_y;
                        player.squads.insert(
                            squad,
                            SquadOrder {
                                target_x,
                                target_y,
                                focus_building_id: 0,
                                target_owner_id: 0,
                            },
                        );
                    }
                    for u in &mut self.units {
                        if u.owner_id == player_id && u.hp > 0 && u.squad == squad {
                            u.target_id = 0;
                        }
                    }
                }
            }
            if changed {
                let to_ring = self.ring_for_radius(target_x.hypot(target_y));
                if let Some(tlog) = self.telemetry.as_mut() {
                    let sec = self.tick as f32 / f32::from(self.config.world.tick_rate.max(1));
                    let cmd = if m == ArmyMode::Rally {
                        "rally"
                    } else {
                        "defend"
                    };
                    tlog.log_action(
                        self.tick,
                        sec,
                        player_id,
                        is_bot,
                        cmd,
                        zone_ring,
                        json!({"to_ring": to_ring}),
                    );
                }
            }
        }
        None
    }

    pub(super) fn cmd_set_base_move_or_focus(
        &mut self,
        player_id: PlayerId,
        target_x: f32,
        target_y: f32,
        focus_building_id: u32,
    ) -> Option<u8> {
        if !target_x.is_finite() || !target_y.is_finite() {
            return Some(3);
        }
        if focus_building_id != 0 {
            let caller_is_bot = self
                .players
                .get(&player_id)
                .is_some_and(|p| p.is_bot && !p.is_hive);
            if self.metrics_enabled
                && caller_is_bot
                && self.point_targets_shielded_enemy(player_id, target_x, target_y, focus_building_id)
            {
                self.metrics.shielded_attack_attempts += 1;
            }
            let valid = self.buildings.iter().any(|b| {
                b.id == focus_building_id && b.hp > 0 && b.owner_id != player_id
            });
            if !valid {
                if let Some(p) = self.players.get_mut(&player_id) {
                    p.base_focus_building_id = 0;
                }
                return Some(4);
            }
            if let Some(p) = self.players.get_mut(&player_id) {
                p.base_focus_building_id = focus_building_id;
                p.base_move_target = None;
            }
            return None;
        }
        let max_r = self.config.world.map_radius;
        let r = target_x.hypot(target_y);
        let (tx, ty) = if r > max_r && r > 0.001 {
            (target_x / r * max_r, target_y / r * max_r)
        } else {
            (target_x, target_y)
        };
        if let Some(p) = self.players.get_mut(&player_id) {
            p.base_focus_building_id = 0;
            p.base_move_target = Some((tx, ty));
        }
        None
    }

    pub(super) fn cmd_set_squad_target(
        &mut self,
        player_id: PlayerId,
        squad: u8,
        mut target_x: f32,
        mut target_y: f32,
        focus_building_id: u32,
    ) -> Option<u8> {
        if !target_x.is_finite() || !target_y.is_finite() {
            return Some(3);
        }
        let mut resolved_focus = 0_u32;
        let mut resolved_owner = 0_u32;
        if focus_building_id != 0 {
            if let Some(b) = self
                .buildings
                .iter()
                .find(|b| b.id == focus_building_id && b.hp > 0 && b.owner_id != player_id)
            {
                resolved_focus = b.id;
                resolved_owner = b.owner_id;
                if b.owner_id == 0 {
                    target_x = b.rel_x;
                    target_y = b.rel_y;
                } else if let Some(z) = self.zones.get(&b.owner_id) {
                    target_x = z.x + b.rel_x;
                    target_y = z.y + b.rel_y;
                }
            }
        }
        if self.metrics_enabled
            && self
                .players
                .get(&player_id)
                .is_some_and(|p| p.is_bot && !p.is_hive)
        {
            self.metrics.bot_squad_cmd_switches += 1;
            if self.point_targets_shielded_enemy(player_id, target_x, target_y, resolved_focus) {
                self.metrics.shielded_attack_attempts += 1;
            }
        }
        let order = SquadOrder {
            target_x,
            target_y,
            focus_building_id: resolved_focus,
            target_owner_id: if self.players.get(&player_id).is_some_and(|p| p.is_hive) {
                resolved_owner
            } else {
                0
            },
        };
        let is_single_squad_player = self
            .players
            .get(&player_id)
            .is_some_and(|p| !p.is_hive);
        if is_single_squad_player {
            let has_squad_1 = self
                .units
                .iter()
                .any(|u| u.owner_id == player_id && u.hp > 0 && u.squad == 1);
            let has_any_unit = has_squad_1
                || self
                    .units
                    .iter()
                    .any(|u| u.owner_id == player_id && u.hp > 0);
            if !has_any_unit {
                return None;
            }
            // squad == 0 (dispatched from Base) or no active squad 1 yet -> transfer all current drones to squad 1.
            // squad == 1 when squad 1 already exists -> retarget ONLY squad 1 so base garrison stays put when reinforce is OFF.
            let pull_base_garrison = squad == 0 || !has_squad_1;
            if let Some(player) = self.players.get_mut(&player_id) {
                player.army_mode = ArmyMode::Rally;
                player.rally_x = target_x;
                player.rally_y = target_y;
                player.base_rally = None;
                player.next_squad_id = 1;
                player.squads.clear();
                player.squads.insert(1, order);
            }
            for u in &mut self.units {
                if u.owner_id == player_id && u.hp > 0 {
                    if pull_base_garrison || u.squad == 1 {
                        u.squad = 1;
                        u.target_id = 0;
                    }
                }
            }
            return None;
        }
        if squad == 0 {
            let has_base_units = self
                .units
                .iter()
                .any(|u| u.owner_id == player_id && u.hp > 0 && u.squad == 0);
            if !has_base_units {
                return None;
            }
            let assigned = if let Some(player) = self.players.get_mut(&player_id) {
                player.army_mode = ArmyMode::Rally;
                player.rally_x = target_x;
                player.rally_y = target_y;
                player.base_rally = None;
                let new_id = (1..=5_u8)
                    .find(|id| !player.squads.contains_key(id))
                    .unwrap_or_else(|| *player.squads.keys().min().unwrap_or(&1));
                player.next_squad_id = new_id;
                player.squads.insert(new_id, order);
                Some(new_id)
            } else {
                None
            };
            if let Some(sid) = assigned {
                for u in &mut self.units {
                    if u.owner_id == player_id && u.hp > 0 && u.squad == 0 {
                        u.squad = sid;
                        u.target_id = 0;
                    }
                }
            }
        } else {
            let has_squad_units = self
                .units
                .iter()
                .any(|u| u.owner_id == player_id && u.hp > 0 && u.squad == squad);
            if has_squad_units {
                if let Some(player) = self.players.get_mut(&player_id) {
                    player.army_mode = ArmyMode::Rally;
                    player.rally_x = target_x;
                    player.rally_y = target_y;
                    player.squads.insert(squad, order);
                }
                for u in &mut self.units {
                    if u.owner_id == player_id && u.hp > 0 && u.squad == squad {
                        u.target_id = 0;
                    }
                }
            }
        }
        None
    }

    pub(super) fn cmd_teleport_zone(
        &mut self,
        player_id: PlayerId,
        target_x: f32,
        target_y: f32,
    ) -> Option<u8> {
        if !target_x.is_finite() || !target_y.is_finite() {
            return Some(12);
        }
        let already_charging = self
            .players
            .get(&player_id)
            .map(|p| p.pending_teleport.is_some())
            .unwrap_or(false);
        if already_charging {
            return Some(11);
        }
        let Some(zone) = self.zones.get(&player_id).cloned() else {
            return Some(1);
        };
        let target_r = target_x.hypot(target_y);
        let hq_lvl = self.hq_level_of(player_id);
        let r_eq = self.equilibrium_radius(player_id);
        let min_r = self.min_radius_for_hq(hq_lvl, zone.radius);
        let max_map_r = (self.config.world.map_radius - zone.radius).max(0.0);
        if target_r < min_r || target_r > max_map_r {
            return Some(12);
        }
        if hq_lvl >= 2 {
            let ring_border = if hq_lvl == 2 {
                self.config.world.ring1_radius
            } else {
                self.config.world.ring2_radius
            };
            let ext_r = self.beacon_ext_radius();
            for b in &self.buildings {
                if b.owner_id == player_id && b.kind == 5 && b.hp > 0 {
                    let node_r = (target_x + b.rel_x).hypot(target_y + b.rel_y);
                    if node_r < ring_border + ext_r + 20.0 {
                        return Some(12);
                    }
                }
            }
        }
        if !self.has_vision_at(player_id, target_x, target_y) {
            return Some(18);
        }

        let zone_clearance = self.config.world.teleport_zone_clearance;
        for other in self.zones.values() {
            if other.player_id == player_id {
                continue;
            }
            if (target_x - other.x).hypot(target_y - other.y)
                < zone.radius + other.radius + zone_clearance
            {
                return Some(13);
            }
        }
        let node_clearance = self.config.world.teleport_node_clearance;
        let ext_r = self.beacon_ext_radius();
        for b in &self.buildings {
            if b.owner_id != player_id && b.kind == 5 && b.hp > 0 {
                if let Some(other) = self.zones.get(&b.owner_id) {
                    if (target_x - (other.x + b.rel_x)).hypot(target_y - (other.y + b.rel_y))
                        < zone.radius + ext_r + node_clearance
                    {
                        return Some(13);
                    }
                }
            }
        }

        let combat_level_sum: u32 = self
            .buildings
            .iter()
            .filter(|b| {
                b.owner_id == player_id && b.hp > 0 && (b.kind == 2 || b.kind == 3 || b.kind == 5)
            })
            .map(|b| u32::from(b.level))
            .sum();
        let dist = (target_x - zone.x).hypot(target_y - zone.y);
        let ring_pen = self.config.world.teleport_ring_penalty;
        let cost = (self.config.world.teleport_base_cost
            + (combat_level_sum as f32) * self.config.world.teleport_module_cost
            + dist * self.config.world.teleport_dist_factor
            + (target_r - r_eq).abs() * ring_pen)
            .round();
        let charge_sec = self.config.world.teleport_charge_sec.max(0.05);

        let Some(player) = self.players.get_mut(&player_id) else {
            return Some(1);
        };
        if player.energy < cost {
            return Some(2);
        }
        player.energy -= cost;
        player.spawn_protection_left = 0.0;
        player.hq_upgrade_shield = false;
        player.last_teleport_sec = player.survival_sec;
        player.pending_teleport = Some(PendingTeleport {
            target_x,
            target_y,
            remaining_sec: charge_sec,
            total_sec: charge_sec,
        });
        let is_bot = player.is_bot;
        let ring = self.ring_for_radius(target_r);
        if let Some(tlog) = self.telemetry.as_mut() {
            let sec = self.tick as f32 / f32::from(self.config.world.tick_rate.max(1));
            tlog.log_action(
                self.tick,
                sec,
                player_id,
                is_bot,
                "tp",
                ring,
                json!({"cost": cost}),
            );
        }
        None
    }

    pub(in super::super) fn step_teleport(&mut self, dt: f32) {
        let pull_speed = self.config.world.teleport_patrol_pull_speed;
        let map_r = self.config.world.map_radius;
        let mut charging: Vec<(PlayerId, f32, f32)> = Vec::new();
        let mut completed: Vec<(PlayerId, f32, f32)> = Vec::new();

        for (&pid, player) in &mut self.players {
            let Some(tp) = player.pending_teleport.as_mut() else {
                continue;
            };
            tp.remaining_sec -= dt;
            if tp.remaining_sec <= 0.0 {
                let (tx, ty) = (tp.target_x, tp.target_y);
                player.pending_teleport = None;
                player.base_rally = None;
                completed.push((pid, tx, ty));
            } else if let Some(z) = self.zones.get(&pid) {
                charging.push((pid, z.x, z.y));
            }
        }

        if !charging.is_empty() {
            let max_step = pull_speed * dt;
            for u in &mut self.units {
                if u.hp == 0 || u.squad != 0 {
                    continue;
                }
                if let Some(&(_, zx, zy)) = charging.iter().find(|&&(pid, _, _)| pid == u.owner_id) {
                    let dx = zx - u.x;
                    let dy = zy - u.y;
                    let dist = dx.hypot(dy);
                    if dist > 1.0 {
                        let step = dist.min(max_step);
                        u.x += (dx / dist) * step;
                        u.y += (dy / dist) * step;
                    }
                }
            }
        }

        for (pid, tx, ty) in completed {
            let hq_lvl = self.hq_level_of(pid);
            let zone_r = self.zones.get(&pid).map(|z| z.radius).unwrap_or(0.0);
            let min_r = self.min_radius_for_hq(hq_lvl, zone_r);
            if min_r > 0.0 && tx.hypot(ty) < min_r {
                continue;
            }
            let Some((dx, dy, from_r)) = self.zones.get_mut(&pid).map(|z| {
                let from_r = z.x.hypot(z.y);
                let dx = tx - z.x;
                let dy = ty - z.y;
                z.x = tx;
                z.y = ty;
                (dx, dy, from_r)
            }) else {
                continue;
            };

            let clamp_r = (map_r - 16.0).max(0.0);
            let clamp_r2 = clamp_r * clamp_r;
            for u in &mut self.units {
                if u.owner_id == pid && u.hp > 0 && u.squad == 0 {
                    u.x += dx;
                    u.y += dy;
                    u.target_id = 0;
                    let d2 = u.x * u.x + u.y * u.y;
                    if d2 > clamp_r2 {
                        let d = d2.sqrt();
                        if d > 0.001 {
                            u.x = u.x / d * clamp_r;
                            u.y = u.y / d * clamp_r;
                        }
                    }
                }
            }

            // Clear enemy squads' focus_building_id targeting this teleported base if the new position is out of vision.
            let mut clear_focus: Vec<(PlayerId, u8)> = Vec::new();
            for (&other_pid, other_p) in &self.players {
                if other_pid == pid || other_p.is_hive {
                    continue;
                }
                for (&sid, ord) in &other_p.squads {
                    if ord.focus_building_id == 0 {
                        continue;
                    }
                    if let Some(b) = self
                        .buildings
                        .iter()
                        .find(|b| b.id == ord.focus_building_id && b.owner_id == pid && b.hp > 0)
                    {
                        let new_bx = tx + b.rel_x;
                        let new_by = ty + b.rel_y;
                        if !self.has_vision_at(other_pid, new_bx, new_by) {
                            clear_focus.push((other_pid, sid));
                        }
                    }
                }
            }
            for (other_pid, sid) in clear_focus {
                if let Some(other_p) = self.players.get_mut(&other_pid) {
                    if let Some(ord) = other_p.squads.get_mut(&sid) {
                        ord.focus_building_id = 0;
                    }
                }
            }

            if let Some(tlog) = self.telemetry.as_mut() {
                let sec = self.tick as f32 / f32::from(self.config.world.tick_rate.max(1));
                let target_r = tx.hypot(ty);
                tlog.log_milestone(
                    self.tick,
                    sec,
                    pid,
                    "teleport",
                    json!({"from_r": from_r.round(), "to_r": target_r.round()}),
                );
            }
        }
    }

    fn point_targets_shielded_enemy(
        &self,
        player_id: PlayerId,
        tx: f32,
        ty: f32,
        focus_building_id: u32,
    ) -> bool {
        if focus_building_id != 0 {
            if let Some(b) = self.buildings.iter().find(|b| b.id == focus_building_id) {
                if b.owner_id != 0
                    && b.owner_id != player_id
                    && self
                        .players
                        .get(&b.owner_id)
                        .is_some_and(|p| p.spawn_protection_left > 0.0)
                {
                    return true;
                }
            }
        }
        for (&zid, z) in &self.zones {
            if zid == player_id {
                continue;
            }
            if self
                .players
                .get(&zid)
                .is_some_and(|p| !p.is_hive && p.spawn_protection_left > 0.0)
            {
                let r = z.radius + 36.0;
                if (tx - z.x).powi(2) + (ty - z.y).powi(2) <= r * r {
                    return true;
                }
            }
        }
        false
    }
}
