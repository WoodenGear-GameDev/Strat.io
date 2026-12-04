use std::collections::HashMap;
use std::f32::consts::TAU;

use rand::Rng;

use crate::protocol::ClientMessage;
use crate::telemetry::SRC_UNKNOWN;
use crate::types::{ArmyMode, Building, PlayerId, PlayerState, Zone};

use super::super::hex::hex_to_rel;
use super::super::World;

impl World {
    pub(super) fn step_hives(&mut self, dt: f32) {
        let target_count = self.config.pve.hive_count;
        if target_count == 0 {
            return;
        }

        let mut live_hives: Vec<PlayerId> = self
            .players
            .values()
            .filter(|p| p.is_hive)
            .map(|p| p.id)
            .collect();
        live_hives.sort_unstable();

        if live_hives.len() < target_count {
            self.hive_respawn_accum -= dt;
            if self.hive_respawn_accum <= 0.0 {
                self.spawn_hive();
                self.hive_respawn_accum = if live_hives.len() + 1 < target_count {
                    0.5
                } else {
                    self.config.pve.hive_respawn_sec.max(5.0)
                };
            }
        } else {
            self.hive_respawn_accum = self.config.pve.hive_respawn_sec.max(5.0);
        }

        if live_hives.is_empty() {
            return;
        }

        let regrow_cd = self.config.pve.hive_regrow_interval_sec.max(1.0);
        let mut ready_hives = Vec::new();
        for &pid in &live_hives {
            if let Some(p) = self.players.get_mut(&pid) {
                p.bot_think_cooldown -= dt;
                if p.bot_think_cooldown <= 0.0 {
                    p.bot_think_cooldown = regrow_cd * self.rng.gen_range(0.85..1.15);
                    ready_hives.push(pid);
                }
            }
        }

        for pid in ready_hives {
            self.hive_regrow_step(pid);
            self.hive_aggro_step(pid);
        }

        // Validate active Hive punitive squads: once dispatched, a punitive squad keeps destroying
        // ALL of the violator's generators until every generator is gone or the squad dies
        // (or the victim upgraded to Lv2+ and left Ring 1). New squads are still only dispatched
        // when a Lv1 player has > gen_limit generators.
        let gen_limit = self.config.pve.hive_greedy_lv1_gen_limit;
        for &pid in &live_hives {
            self.hive_validate_active_squads(pid);
        }

        // Balance Guardian immediate check: if any Lv1 player has > limit generators,
        // dispatch punitive squads immediately without waiting for the regrow cooldown.
        if gen_limit > 0 && self.has_greedy_lv1_player(gen_limit) {
            for pid in live_hives {
                self.hive_punish_greedy_lv1(pid, gen_limit);
            }
        }
    }

    fn hive_validate_active_squads(&mut self, pid: PlayerId) {
        let Some(squads_snapshot) = self.players.get(&pid).map(|p| {
            let mut v: Vec<(u8, u32, PlayerId)> = p
                .squads
                .iter()
                .map(|(&sq, o)| (sq, o.focus_building_id, o.target_owner_id))
                .collect();
            v.sort_unstable_by_key(|&(sq, _, _)| sq);
            v
        }) else {
            return;
        };
        if squads_snapshot.is_empty() {
            return;
        }
        let ring1_r2 = self.config.world.ring1_radius * self.config.world.ring1_radius;
        let mut to_cancel: Vec<u8> = Vec::new();
        let mut to_retarget: Vec<(u8, u32, f32, f32)> = Vec::new();

        for (sq, focus_bid, target_owner) in squads_snapshot {
            if target_owner == 0 {
                continue;
            }
            let Some(_victim) = self.players.get(&target_owner) else {
                to_cancel.push(sq);
                continue;
            };
            let Some(vz) = self.zones.get(&target_owner) else {
                to_cancel.push(sq);
                continue;
            };
            let live_gens: Vec<(u32, f32, f32)> = self
                .buildings
                .iter()
                .filter(|b| b.owner_id == target_owner && b.kind == 1 && b.hp > 0)
                .filter_map(|b| {
                    let gx = vz.x + b.rel_x;
                    let gy = vz.y + b.rel_y;
                    ((gx * gx + gy * gy) < ring1_r2).then_some((b.id, gx, gy))
                })
                .collect();

            // Never let Hive squads cross Ring 1 into Ring 2+: cancel immediately if victim's base left Ring 1.
            let still_valid = (vz.x * vz.x + vz.y * vz.y) < ring1_r2 && !live_gens.is_empty();
            if !still_valid {
                to_cancel.push(sq);
                continue;
            }
            // If focused generator died while victim still has live generators, lock onto the next one
            let focus_alive = live_gens.iter().any(|&(gid, _, _)| gid == focus_bid);
            if !focus_alive {
                if let Some(&(next_gid, gx, gy)) = live_gens.first() {
                    to_retarget.push((sq, next_gid, gx, gy));
                }
            }
        }

        if !to_cancel.is_empty() {
            if let Some(p) = self.players.get_mut(&pid) {
                for &sq in &to_cancel {
                    p.squads.remove(&sq);
                }
                if p.squads.is_empty() {
                    p.army_mode = ArmyMode::Defend;
                }
            }
            for u in &mut self.units {
                if u.owner_id == pid && u.hp > 0 && to_cancel.contains(&u.squad) {
                    u.squad = 0;
                    u.target_id = 0;
                }
            }
        }
        if !to_retarget.is_empty() {
            if let Some(p) = self.players.get_mut(&pid) {
                for (sq, next_gid, gx, gy) in to_retarget {
                    if let Some(o) = p.squads.get_mut(&sq) {
                        o.focus_building_id = next_gid;
                        o.target_x = gx;
                        o.target_y = gy;
                    }
                }
            }
        }
    }

    fn has_greedy_lv1_player(&self, gen_limit: usize) -> bool {
        let ring1_r2 = self.config.world.ring1_radius * self.config.world.ring1_radius;
        let mut gen_counts: HashMap<PlayerId, usize> = HashMap::new();
        for b in &self.buildings {
            if b.kind == 1 && b.hp > 0 && b.owner_id != 0 {
                if self
                    .players
                    .get(&b.owner_id)
                    .is_some_and(|p| !p.is_hive && p.hq_level == 1)
                    && self
                        .zones
                        .get(&b.owner_id)
                        .is_some_and(|z| (z.x * z.x + z.y * z.y) < ring1_r2)
                {
                    let c = gen_counts.entry(b.owner_id).or_insert(0);
                    *c += 1;
                    if *c > gen_limit {
                        return true;
                    }
                }
            }
        }
        false
    }

    fn spawn_hive(&mut self) -> PlayerId {
        let player_id = self.next_player_id;
        self.next_player_id = self.next_player_id.wrapping_add(1).max(1);

        let ring1_r = self.config.world.ring1_radius;
        let min_r = 260.0_f32;
        let max_r = (ring1_r - 260.0).max(min_r + 60.0);
        let hq_lvl = self.config.pve.hive_hq_level.clamp(1, 3);
        let zone_r = self.config.hq_zone_radius(hq_lvl);

        // Pick the center of the largest angular gap between existing hives for even Ring 1 distribution
        let mut hive_angles: Vec<f32> = self
            .players
            .values()
            .filter(|p| p.is_hive)
            .filter_map(|p| self.zones.get(&p.id))
            .map(|z| z.y.atan2(z.x).rem_euclid(TAU))
            .collect();
        let base_angle = if hive_angles.is_empty() {
            self.rng.gen_range(0.0..TAU)
        } else {
            hive_angles.sort_by(|a, b| a.total_cmp(b));
            let mut best_gap = -1.0_f32;
            let mut best_mid = 0.0_f32;
            let n = hive_angles.len();
            for i in 0..n {
                let a0 = hive_angles[i];
                let a1 = if i + 1 < n {
                    hive_angles[i + 1]
                } else {
                    hive_angles[0] + TAU
                };
                let gap = a1 - a0;
                if gap > best_gap {
                    best_gap = gap;
                    best_mid = (a0 + gap * 0.5).rem_euclid(TAU);
                }
            }
            best_mid
        };

        let (mut spawn_x, mut spawn_y) = (base_angle.cos() * ((min_r + max_r) * 0.5), base_angle.sin() * ((min_r + max_r) * 0.5));
        let mut best_clearance = f32::NEG_INFINITY;
        for attempt in 0..24 {
            let spread = if attempt < 12 { 0.22 } else { 0.65 };
            let angle = (base_angle + self.rng.gen_range(-spread..=spread)).rem_euclid(TAU);
            let dist = self.rng.gen_range(min_r..=max_r);
            let cx = angle.cos() * dist;
            let cy = angle.sin() * dist;
            let mut min_clear = f32::MAX;
            for z in self.zones.values() {
                let clear = (cx - z.x).hypot(cy - z.y) - (zone_r + z.radius);
                if clear < min_clear {
                    min_clear = clear;
                }
            }
            if min_clear > best_clearance {
                best_clearance = min_clear;
                spawn_x = cx;
                spawn_y = cy;
                if best_clearance >= 260.0 {
                    break;
                }
            }
        }

        let hq_cfg = self.config.buildings.get("hq");
        let hq_kind = hq_cfg.map(|c| c.kind_id).unwrap_or(0);
        let hq_lvl_cfg = hq_cfg.and_then(|c| c.levels.get(usize::from(hq_lvl - 1)));
        let hq_hp = hq_lvl_cfg.map(|l| l.hp).unwrap_or(3200);

        let hive_idx = self.players.values().filter(|p| p.is_hive).count() + 1;
        let player = PlayerState {
            id: player_id,
            user_id: None,
            name: format!("Улей-{hive_idx}"),
            skin_id: 0,
            energy: 450.0,
            trophies: 0.0,
            total_energy_earned: 0.0,
            unit_cap: 0,
            hq_level: hq_lvl,
            army_mode: ArmyMode::Defend,
            rally_x: spawn_x,
            rally_y: spawn_y,
            spawn_protection_left: 0.0,
            score: 0,
            kills: 0,
            buildings_destroyed: 0,
            survival_sec: 0.0,
            is_bot: false,
            is_hive: true,
            bot_tier: 0,
            bot_think_cooldown: self.rng.gen_range(1.2..2.5),
            pending_teleport: None,
            spawn_counter: 0,
            last_damaged_sec: -100.0,
            last_attacker_id: 0,
            bot_archetype: 0,
            hq_upgrade_shield: false,
            bot_known_intel: HashMap::new(),
            bot_mission: crate::types::SquadMissionState::default(),
            bot_scout_angle: 0.0,
            last_teleport_sec: -100.0,
            squads: HashMap::new(),
            next_squad_id: 1,
            base_rally: None,
            reinforce_squad: None,
            hq_drone_dmg_taken: 0,
            hq_turret_dmg_taken: 0,
            repair_save_deadline: 0.0,
            escape_tp_deadline: 0.0,
            escape_tp_was_lv3: false,
            base_move_target: None,
            base_focus_building_id: 0,
            processed_cmd_seq: 0,
        };

        let zone = Zone {
            player_id,
            x: spawn_x,
            y: spawn_y,
            radius: zone_r,
            team_id: 0,
            skin_id: 0,
        };

        let hq_id = self.alloc_entity_id();
        let hq = Building {
            id: hq_id,
            owner_id: player_id,
            kind: hq_kind,
            level: hq_lvl,
            meta: 0,
            rel_x: 0.0,
            rel_y: 0.0,
            hp: hq_hp,
            max_hp: hq_hp,
            angle: 0,
            cooldown_left: 0.0,
            invested_cost: 0.0,
            invested_trophies: 0.0,
            last_hit_by: None,
            last_hit_src: SRC_UNKNOWN,
            ruin_left: 0.0,
            repair_left_sec: 0.0,
            repair_total_sec: 0.0,
            repair_hp_left: 0,
            repair_hp_accum: 0.0,
            reconfig_left_sec: 0.0,
            last_mode_switch_sec: -100.0,
            last_fire_target_owner: 0,
            last_fire_elapsed: -100.0,
        };

        self.players.insert(player_id, player);
        self.zones.insert(player_id, zone);
        self.buildings.push(hq);

        // Seed fortified hive structure: Nodes -> Turrets -> Barracks (Raiders + Archers) -> Generators
        let target_nodes = self.config.pve.hive_target_nodes;
        let target_turrets = self.config.pve.hive_target_turrets;
        let target_barracks = self.config.pve.hive_target_barracks;
        let target_gens = self.config.pve.hive_target_generators;

        for _ in 0..target_nodes {
            self.hive_place_module(player_id, 5, hq_lvl, 0, true);
        }
        for _ in 0..target_turrets {
            self.hive_place_module(player_id, 2, hq_lvl, 0, true);
        }
        for i in 0..target_barracks {
            // Mix Raiders (0) and Archers (1 << 2) so Hive squads are resilient & dangerous
            let meta = if hq_lvl >= 2 && i % 3 == 1 { 1_u8 << 2 } else { 0_u8 };
            self.hive_place_module(player_id, 3, hq_lvl, meta, true);
        }
        for _ in 0..target_gens {
            self.hive_place_module(player_id, 1, hq_lvl, 0, true);
        }
        self.recompute_unit_cap(player_id);
        player_id
    }

    fn hive_place_module(
        &mut self,
        pid: PlayerId,
        kind: u8,
        level: u8,
        meta: u8,
        free_seed: bool,
    ) -> bool {
        let lvl = level.clamp(1, 3);
        let cost = self.building_build_cost(kind);
        if !free_seed {
            let energy = self.players.get(&pid).map(|p| p.energy).unwrap_or(0.0);
            if energy < cost {
                return false;
            }
        }
        let hex_size = self.config.world.hex_size;
        let _ = self.ensure_base_grid(pid);
        let pos = if kind == 1 {
            let len = self
                .base_grid_cache
                .get(&pid)
                .map(|c| c.free_rhombuses.len())
                .unwrap_or(0);
            if len == 0 {
                None
            } else {
                let idx = self.rng.gen_range(0..len);
                self.base_grid_cache
                    .get(&pid)
                    .map(|c| c.free_rhombuses[idx].1)
            }
        } else {
            let len = self
                .base_grid_cache
                .get(&pid)
                .map(|c| c.free_hexes.len())
                .unwrap_or(0);
            if len == 0 {
                None
            } else if kind == 5 {
                self.base_grid_cache.get(&pid).and_then(|c| {
                    c.free_hexes
                        .iter()
                        .copied()
                        .max_by(|a, b| {
                            let (ax, ay) = hex_to_rel(a.0, a.1, hex_size);
                            let (bx, by) = hex_to_rel(b.0, b.1, hex_size);
                            (ax * ax + ay * ay)
                                .partial_cmp(&(bx * bx + by * by))
                                .unwrap_or(std::cmp::Ordering::Equal)
                        })
                        .map(|(q, r)| hex_to_rel(q, r, hex_size))
                })
            } else if kind == 2 {
                // Place Hive turrets on outer perimeter, spread apart from existing turrets
                let existing_turrets: Vec<(f32, f32)> = self
                    .buildings
                    .iter()
                    .filter(|b| b.owner_id == pid && b.kind == 2 && b.hp > 0)
                    .map(|b| (b.rel_x, b.rel_y))
                    .collect();
                self.base_grid_cache.get(&pid).and_then(|c| {
                    c.free_hexes
                        .iter()
                        .copied()
                        .max_by(|a, b| {
                            let score_of = |(q, r): (i32, i32)| {
                                let (cx, cy) = hex_to_rel(q, r, hex_size);
                                let dist_hq = cx.hypot(cy);
                                let min_t = existing_turrets
                                    .iter()
                                    .map(|&(tx, ty)| (cx - tx).hypot(cy - ty))
                                    .fold(200.0_f32, f32::min);
                                dist_hq + min_t * 0.75
                            };
                            score_of(*a)
                                .partial_cmp(&score_of(*b))
                                .unwrap_or(std::cmp::Ordering::Equal)
                        })
                        .map(|(q, r)| hex_to_rel(q, r, hex_size))
                })
            } else {
                let idx = self.rng.gen_range(0..len);
                self.base_grid_cache.get(&pid).map(|c| {
                    let (q, r) = c.free_hexes[idx];
                    hex_to_rel(q, r, hex_size)
                })
            }
        };
        let Some((rel_x, rel_y)) = pos else {
            return false;
        };
        let lvl = if kind == 2 { 1 } else { lvl };
        let hp = self
            .config
            .building_by_kind(kind)
            .and_then(|c| c.levels.get(usize::from(lvl - 1)).or_else(|| c.levels.first()))
            .map(|l| l.hp)
            .unwrap_or(200);
        if !free_seed {
            if let Some(p) = self.players.get_mut(&pid) {
                p.energy = (p.energy - cost).max(0.0);
            }
        }
        let id = self.alloc_entity_id();
        self.buildings.push(Building {
            id,
            owner_id: pid,
            kind,
            level: lvl,
            meta,
            rel_x,
            rel_y,
            hp,
            max_hp: hp,
            angle: 0,
            cooldown_left: 0.0,
            invested_cost: cost,
            invested_trophies: 0.0,
            last_hit_by: None,
            last_hit_src: SRC_UNKNOWN,
            ruin_left: 0.0,
            repair_left_sec: 0.0,
            repair_total_sec: 0.0,
            repair_hp_left: 0,
            repair_hp_accum: 0.0,
            reconfig_left_sec: 0.0,
            last_mode_switch_sec: -100.0,
            last_fire_target_owner: 0,
            last_fire_elapsed: -100.0,
        });
        self.invalidate_base_grid(pid);
        self.recompute_unit_cap(pid);
        true
    }

    fn hive_regrow_step(&mut self, pid: PlayerId) {
        let hq_lvl = self.hq_level_of(pid).clamp(1, 3);
        let mut nodes = 0_usize;
        let mut turrets = 0_usize;
        let mut barracks = 0_usize;
        let mut archer_barracks = 0_usize;
        let mut gens = 0_usize;
        let mut repair_target: Option<u32> = None;
        let mut worst_ratio = 0.85_f32;
        for b in &self.buildings {
            if b.owner_id != pid || b.hp == 0 {
                continue;
            }
            if b.repair_left_sec <= 0.0 && b.hp < b.max_hp {
                let ratio = (b.hp as f32) / (b.max_hp.max(1) as f32);
                let priority = if b.kind == 0 { ratio * 0.7 } else { ratio };
                if priority < worst_ratio {
                    worst_ratio = priority;
                    repair_target = Some(b.id);
                }
            }
            match b.kind {
                1 => gens += 1,
                2 => turrets += 1,
                3 => {
                    barracks += 1;
                    if ((b.meta >> 2) & 0x07) == 1 {
                        archer_barracks += 1;
                    }
                }
                5 => nodes += 1,
                _ => {}
            }
        }
        if let Some(bid) = repair_target {
            let _ = self.apply_command(pid, ClientMessage::RepairBuilding { building_id: bid });
        }
        if nodes < self.config.pve.hive_target_nodes {
            let _ = self.hive_place_module(pid, 5, hq_lvl, 0, false);
        } else if turrets < self.config.pve.hive_target_turrets {
            let _ = self.hive_place_module(pid, 2, hq_lvl, 0, false);
        } else if barracks < self.config.pve.hive_target_barracks {
            let want_archer = hq_lvl >= 2 && archer_barracks == 0 && barracks >= 1;
            let meta = if want_archer { 1_u8 << 2 } else { 0_u8 };
            let _ = self.hive_place_module(pid, 3, hq_lvl, meta, false);
        } else if gens < self.config.pve.hive_target_generators {
            let _ = self.hive_place_module(pid, 1, hq_lvl, 0, false);
        }
    }

    fn hive_squad_counts(&self, pid: PlayerId) -> (usize, usize) {
        let mut garrison = 0_usize;
        let mut active_squads = 0_usize;
        let mut seen_sq = [false; 16];
        for u in &self.units {
            if u.owner_id == pid && u.hp > 0 {
                if u.squad == 0 {
                    garrison += 1;
                } else {
                    let s = usize::from(u.squad);
                    if s < seen_sq.len() && !seen_sq[s] {
                        seen_sq[s] = true;
                        active_squads += 1;
                    }
                }
            }
        }
        (garrison, active_squads)
    }

    /// Omniscient balance-guardian check: if any Lv1 player has more than `gen_limit` live generators,
    /// immediately dispatch a punitive squad toward their excess generators.
    fn hive_punish_greedy_lv1(&mut self, pid: PlayerId, gen_limit: usize) -> bool {
        let Some(hz) = self.zones.get(&pid).cloned() else {
            return false;
        };
        let (garrison, active_squads) = self.hive_squad_counts(pid);
        if garrison < 2 || active_squads >= 4 {
            return false;
        }

        let ring1_r2 = self.config.world.ring1_radius * self.config.world.ring1_radius;
        let mut gen_counts: HashMap<PlayerId, (usize, Option<(u32, f32, f32)>)> = HashMap::new();
        for b in &self.buildings {
            if b.kind != 1 || b.hp == 0 || b.owner_id == 0 {
                continue;
            }
            if !self
                .players
                .get(&b.owner_id)
                .is_some_and(|p| !p.is_hive && p.hq_level == 1)
            {
                continue;
            }
            let Some(z) = self.zones.get(&b.owner_id) else {
                continue;
            };
            if (z.x * z.x + z.y * z.y) >= ring1_r2 {
                continue;
            }
            let entry = gen_counts.entry(b.owner_id).or_insert((0, None));
            entry.0 += 1;
            let gx = z.x + b.rel_x;
            let gy = z.y + b.rel_y;
            if entry.1.is_none() && (gx * gx + gy * gy) < ring1_r2 {
                entry.1 = Some((b.id, gx, gy));
            }
        }

        // Pick closest greedy Lv1 player anywhere on the map that this Hive isn't already punishing
        let existing_orders: Vec<(f32, f32)> = self
            .players
            .get(&pid)
            .map(|p| p.squads.values().map(|o| (o.target_x, o.target_y)).collect())
            .unwrap_or_default();

        let mut best: Option<(PlayerId, u32, f32, f32, f32)> = None;
        for (victim_id, (cnt, gen_pos)) in gen_counts {
            if cnt <= gen_limit {
                continue;
            }
            let Some((gen_id, tx, ty)) = gen_pos else {
                continue;
            };
            // Avoid spamming multiple squads from the same Hive onto the same base in the same instant
            let already_targeted = existing_orders
                .iter()
                .any(|&(ox, oy)| (ox - tx).hypot(oy - ty) < 220.0);
            if already_targeted {
                continue;
            }
            let d2 = (tx - hz.x) * (tx - hz.x) + (ty - hz.y) * (ty - hz.y);
            if best.is_none_or(|(_, _, _, _, bd2)| d2 < bd2) {
                best = Some((victim_id, gen_id, tx, ty, d2));
            }
        }

        if let Some((victim_id, gen_id, tx, ty, _)) = best {
            if self.metrics_enabled {
                let victim_turrets = self
                    .buildings
                    .iter()
                    .filter(|b| b.owner_id == victim_id && b.kind == 2 && b.hp > 0)
                    .count();
                if victim_turrets >= 2 {
                    self.metrics.hive_punitive_triggers_defended += 1;
                } else {
                    self.metrics.hive_punitive_triggers_unprotected += 1;
                }
            }
            let _ = self.apply_command(
                pid,
                ClientMessage::SetSquadTarget {
                    squad: 0,
                    target_x: tx,
                    target_y: ty,
                    focus_building_id: gen_id,
                },
            );
            return true;
        }
        false
    }

    fn hive_aggro_step(&mut self, pid: PlayerId) {
        let Some(hz) = self.zones.get(&pid).cloned() else {
            return;
        };
        let gen_limit = self.config.pve.hive_greedy_lv1_gen_limit;
        if gen_limit > 0 && self.hive_punish_greedy_lv1(pid, gen_limit) {
            return;
        }

        let normal_r = self.config.pve.hive_aggro_range;
        let normal_r2 = normal_r * normal_r;
        let ring1_r2 = self.config.world.ring1_radius * self.config.world.ring1_radius;
        let active_attacker = self.players.get(&pid).and_then(|p| {
            if p.last_attacker_id != 0 && (p.survival_sec - p.last_damaged_sec) < 8.0 {
                Some(p.last_attacker_id)
            } else {
                None
            }
        });

        let (garrison, active_squads) = self.hive_squad_counts(pid);
        if garrison < 2 || active_squads >= 4 {
            return;
        }

        // Hives ONLY attack enemy Generators (kind == 1) strictly inside Ring 1 for:
        // 1) Lv1 players with > gen_limit generators (handled above in hive_punish_greedy_lv1)
        // 2) Lv2+ Ring 1 intruders
        // 3) The confirmed active attacker raiding this Hive whose base is in Ring 1.
        // Never re-aggro on an innocent bystander nearby or fly across Ring 1 into Ring 2.
        let mut best_target: Option<(u32, f32, f32, f32)> = None;
        for b in &self.buildings {
            if b.kind != 1 || b.hp == 0 || b.owner_id == 0 || b.owner_id == pid {
                continue;
            }
            let Some(op) = self.players.get(&b.owner_id) else {
                continue;
            };
            if op.is_hive {
                continue;
            }
            let Some(oz) = self.zones.get(&b.owner_id) else {
                continue;
            };
            if (oz.x * oz.x + oz.y * oz.y) >= ring1_r2 {
                continue;
            }
            let gx = oz.x + b.rel_x;
            let gy = oz.y + b.rel_y;
            if (gx * gx + gy * gy) >= ring1_r2 {
                continue;
            }
            let dx = gx - hz.x;
            let dy = gy - hz.y;
            let d2 = dx * dx + dy * dy;
            let is_ring1_intruder = op.hq_level >= 2;
            let is_raiding_hive = active_attacker == Some(b.owner_id)
                && self.units.iter().any(|u| {
                    u.owner_id == b.owner_id
                        && u.hp > 0
                        && (u.x - hz.x).powi(2) + (u.y - hz.y).powi(2) <= normal_r2
                });
            let triggered = is_ring1_intruder || is_raiding_hive;
            if triggered && best_target.is_none_or(|(_, _, _, bd2)| d2 < bd2) {
                best_target = Some((b.id, gx, gy, d2));
            }
        }
        if let Some((gen_id, tx, ty, _)) = best_target {
            let _ = self.apply_command(
                pid,
                ClientMessage::SetSquadTarget {
                    squad: 0,
                    target_x: tx,
                    target_y: ty,
                    focus_building_id: gen_id,
                },
            );
        }
    }
}
