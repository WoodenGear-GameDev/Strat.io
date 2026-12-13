use std::collections::HashMap;

use serde_json::json;

use crate::telemetry::{tag_name, DST_BUILDING_OFFSET};
use crate::types::{GameOverEvent, PlayerId};

use super::super::World;
use super::los::find_next_focus_toward_hq;

impl World {
    pub(in super::super) fn step_cleanup(&mut self) -> Vec<GameOverEvent> {
        let any_dead_unit = self.units.iter().any(|u| u.hp == 0);
        let any_dead_building = self
            .buildings
            .iter()
            .any(|b| b.hp == 0 && b.ruin_left <= 0.0);
        if !any_dead_unit && !any_dead_building {
            return Vec::new();
        }

        let ring1_r = self.config.world.ring1_radius;
        let ring2_r = self.config.world.ring2_radius;
        let ring3_bonus = self.config.world.ring3_kill_bonus;
        let unit_refund_ratio = self.config.world.unit_kill_energy_refund_ratio;
        let overcap_mult = self.config.world.kill_energy_overcap_mult;
        let mut tlog = self.telemetry.take();
        let owner_rings: HashMap<PlayerId, u8> = if tlog.is_some() {
            self.zones
                .iter()
                .map(|(&pid, z)| {
                    (
                        pid,
                        Self::ring_for_radius_with(
                            (z.x * z.x + z.y * z.y).sqrt(),
                            ring1_r,
                            ring2_r,
                        ),
                    )
                })
                .collect()
        } else {
            HashMap::new()
        };

        if any_dead_unit {
            let mut unit_killers: Vec<(PlayerId, u8, u8, u8, bool, f32, f32)> = Vec::new();
            let mut heat_events: Vec<(f32, f32, f32)> = Vec::new();
            let players_ref = &self.players;
            self.units.retain(|u| {
                if u.hp == 0 {
                    let dr = Self::ring_for_radius_with(
                        (u.x * u.x + u.y * u.y).sqrt(),
                        ring1_r,
                        ring2_r,
                    );
                    heat_events.push((u.x, u.y, 1.0));
                    if let Some(tl) = tlog.as_mut() {
                        let sr = u
                            .last_hit_by
                            .and_then(|k| owner_rings.get(&k).copied())
                            .unwrap_or(0);
                        tl.log_kill(u.last_hit_src, u.kind, sr, dr);
                    }
                    if let Some(k) = u.last_hit_by {
                        let victim_is_hive =
                            players_ref.get(&u.owner_id).is_some_and(|p| p.is_hive);
                        unit_killers.push((
                            k,
                            u.kind,
                            u.last_hit_src,
                            dr,
                            victim_is_hive,
                            u.x,
                            u.y,
                        ));
                    }
                    false
                } else {
                    true
                }
            });

            self.tick_events.combat_heats.extend(heat_events);

            for (k, ukind, _killer_src, death_ring, victim_is_hive, _ux, _uy) in unit_killers {
                let unit_cost = self.unit_energy_cost(ukind);
                let ring_bonus = if death_ring >= 3 { ring3_bonus } else { 1.0 };

                if self.metrics_enabled {
                    let killer_is_hive = self.players.get(&k).is_some_and(|p| p.is_hive);
                    if killer_is_hive {
                        self.metrics.hive_intercept_kills += 1;
                    } else if !victim_is_hive {
                        let r_idx = usize::from(death_ring.clamp(1, 3) - 1);
                        self.metrics.pvp_unit_kills_by_ring[r_idx] += 1;
                    }
                }

                let (gained_e, gained_s) = if victim_is_hive {
                    // Killing Hive drones grants 0 Energy, 0 Essence, and 0 Score so repelling punitive waves
                    // is strictly an expense, never an energy farm.
                    (0.0_f32, 0_u32)
                } else {
                    let base_e = unit_cost * unit_refund_ratio;
                    let base_s = unit_cost * self.config.world.drone_kill_score_mult;
                    ((base_e * ring_bonus).round(), (base_s * ring_bonus).round() as u32)
                };
                let mut killer_is_hive = false;
                if let Some(p) = self.players.get_mut(&k) {
                    killer_is_hive = p.is_hive;
                    if gained_s > 0 {
                        p.score += gained_s;
                    }
                    if !victim_is_hive {
                        p.kills += 1;
                    }
                }
                if self.metrics_enabled && !killer_is_hive && gained_s > 0 {
                    let s_idx = if victim_is_hive { 3 } else { 0 };
                    self.metrics.score_by_source[s_idx] += u64::from(gained_s);
                }
                if gained_e > 0.0 {
                    self.tick_events
                        .energy_grants
                        .push((k, gained_e, overcap_mult));
                }
            }
        }

        if !any_dead_building {
            self.telemetry = tlog;
            return Vec::new();
        }

        // (killer, victim_owner, ring, bkind, invested_cost, invested_trophies, victim_t, is_hive_owner, victim_hq, is_cascade, wx, wy)
        let mut building_destroyers: Vec<(
            PlayerId,
            PlayerId,
            u8,
            u8,
            f32,
            f32,
            f32,
            bool,
            u8,
            bool,
            f32,
            f32,
        )> = Vec::new();
        // (attractor_id, max_hp, ring, last_hit_by, bx, by)
        let mut dead_attractors: Vec<(u32, u32, u8, Option<PlayerId>, f32, f32)> = Vec::new();
        let mut dead_hive_hqs: Vec<(u32, u32, Option<PlayerId>)> = Vec::new();
        let mut hq_destroyed_owners: Vec<(PlayerId, Option<PlayerId>, u8)> = Vec::new();
        // (destroyed_id, victim_owner, rel_x, rel_y) for focus auto-advance toward victim HQ
        let mut destroyed_non_hq: Vec<(u32, PlayerId, f32, f32)> = Vec::new();
        let mut affected_owners: HashMap<PlayerId, (Option<PlayerId>, u8, bool, u8)> =
            HashMap::new();
        let mut b_heat_events: Vec<(f32, f32, f32)> = Vec::new();

        let ruin_block_sec = self.config.world.ruin_block_sec.max(0.0);
        {
            let zones = &self.zones;
            let players = &self.players;
            let buildings = &mut self.buildings;

            buildings.retain_mut(|b| {
                if b.hp == 0 && b.ruin_left <= 0.0 {
                    if b.owner_id == 0 {
                        // Neutral Attractor (kind == 6)
                        b_heat_events.push((b.rel_x, b.rel_y, 5.0));
                        let ring = Self::ring_for_radius_with(
                            (b.rel_x * b.rel_x + b.rel_y * b.rel_y).sqrt(),
                            ring1_r,
                            ring2_r,
                        );
                        dead_attractors.push((
                            b.id,
                            b.max_hp,
                            ring,
                            b.last_hit_by,
                            b.rel_x,
                            b.rel_y,
                        ));
                        return false;
                    }
                    let (is_hive_owner, victim_hq) = players
                        .get(&b.owner_id)
                        .map(|p| (p.is_hive, p.hq_level))
                        .unwrap_or((false, 1));
                    let (ring, wx, wy) = zones
                        .get(&b.owner_id)
                        .map(|z| {
                            let bx = z.x + b.rel_x;
                            let by = z.y + b.rel_y;
                            b_heat_events.push((bx, by, 2.5));
                            let r = Self::ring_for_radius_with(
                                (z.x * z.x + z.y * z.y).sqrt(),
                                ring1_r,
                                ring2_r,
                            );
                            (r, bx, by)
                        })
                        .unwrap_or((2, b.rel_x, b.rel_y));
                    if let Some(tl) = tlog.as_mut() {
                        let sr = b
                            .last_hit_by
                            .and_then(|k| owner_rings.get(&k).copied())
                            .unwrap_or(0);
                        tl.log_kill(b.last_hit_src, DST_BUILDING_OFFSET + b.kind, sr, ring);
                    }
                    if is_hive_owner && b.kind == 0 {
                        dead_hive_hqs.push((b.id, b.max_hp, b.last_hit_by));
                    } else if let Some(k) = b.last_hit_by {
                        let victim_t = if b.kind == 0 && !is_hive_owner {
                            players.get(&b.owner_id).map(|p| p.trophies).unwrap_or(0.0)
                        } else {
                            0.0
                        };
                        building_destroyers.push((
                            k,
                            b.owner_id,
                            ring,
                            b.kind,
                            b.invested_cost,
                            b.invested_trophies,
                            victim_t,
                            is_hive_owner,
                            victim_hq,
                            false,
                            wx,
                            wy,
                        ));
                    }
                    if b.kind == 0 {
                        hq_destroyed_owners.push((b.owner_id, b.last_hit_by, b.last_hit_src));
                    } else {
                        destroyed_non_hq.push((b.id, b.owner_id, b.rel_x, b.rel_y));
                        affected_owners
                            .entry(b.owner_id)
                            .and_modify(|e| {
                                if e.0.is_none() && b.last_hit_by.is_some() {
                                    e.0 = b.last_hit_by;
                                }
                            })
                            .or_insert((b.last_hit_by, ring, is_hive_owner, victim_hq));
                    }
                    if b.kind != 0 && ruin_block_sec > 0.0 {
                        b.ruin_left = ruin_block_sec;
                        return true;
                    }
                    false
                } else {
                    true
                }
            });
        }

        self.tick_events.combat_heats.extend(b_heat_events);

        // Auto-advance base & squad focus targets to next module toward victim HQ when focus target dies
        if !destroyed_non_hq.is_empty() {
            for (dead_id, victim_owner, from_rx, from_ry) in destroyed_non_hq {
                let next_id = find_next_focus_toward_hq(
                    &self.buildings,
                    victim_owner,
                    dead_id,
                    from_rx,
                    from_ry,
                );
                let next_pos = if next_id != 0 {
                    self.buildings
                        .iter()
                        .find(|b| b.id == next_id)
                        .and_then(|b| {
                            self.zones
                                .get(&b.owner_id)
                                .map(|z| (z.x + b.rel_x, z.y + b.rel_y))
                        })
                } else {
                    None
                };
                for p in self.players.values_mut() {
                    if p.base_focus_building_id == dead_id {
                        p.base_focus_building_id = next_id;
                    }
                    for ord in p.squads.values_mut() {
                        if ord.focus_building_id == dead_id {
                            ord.focus_building_id = next_id;
                            if let Some((nx, ny)) = next_pos {
                                ord.target_x = nx;
                                ord.target_y = ny;
                            }
                        }
                    }
                }
            }
        }

        // Honest fixed-point BFS detachment on any destroyed non-HQ module (sorted for determinism);
        // attacker receives 50% reward for every detached module.
        let mut affected_sorted: Vec<(PlayerId, (Option<PlayerId>, u8, bool, u8))> =
            affected_owners.into_iter().collect();
        affected_sorted.sort_unstable_by_key(|&(oid, _)| oid);
        for (owner_id, (killer_opt, ring, is_hive_owner, victim_hq)) in affected_sorted {
            let detached = self.prune_orphaned_buildings(owner_id, true);
            if self.metrics_enabled && !is_hive_owner {
                self.metrics.bfs_cascade_modules_lost += detached.len() as u64;
            }
            if let Some(k) = killer_opt {
                let (zx, zy) = self
                    .zones
                    .get(&owner_id)
                    .map(|z| (z.x, z.y))
                    .unwrap_or((0.0, 0.0));
                for db in detached {
                    building_destroyers.push((
                        k,
                        owner_id,
                        ring,
                        db.kind,
                        db.invested_cost,
                        db.invested_trophies,
                        0.0,
                        is_hive_owner,
                        victim_hq,
                        true,
                        zx + db.rel_x,
                        zy + db.rel_y,
                    ));
                }
            }
        }

        // Distribute Attractor Energy, Essence & Score (75% damage share >=15% max_hp + 25% last-hit).
        for (attr_id, max_hp, ring, killer_opt, _bx, _by) in dead_attractors {
            let r_idx = usize::from(ring.clamp(1, 3) - 1);
            let total_e = self.config.pve.attractor_energy_by_ring[r_idx];
            let total_t = self.config.pve.attractor_trophy_by_ring[r_idx];
            let total_s = self.config.pve.attractor_score_by_ring[r_idx];
            let dmg_map = self.attractor_damage.remove(&attr_id).unwrap_or_default();
            let activated_at = self.attractor_activated_at.remove(&attr_id);
            if self.metrics_enabled {
                let contestants = dmg_map
                    .iter()
                    .filter(|&(&pid, &d)| {
                        d > 0 && !self.players.get(&pid).is_some_and(|p| p.is_hive)
                    })
                    .count() as u64;
                self.metrics.beacons_destroyed += 1;
                self.metrics.beacon_contestants_sum += contestants;
                if let Some(t0) = activated_at {
                    self.metrics
                        .beacon_ttk_sec
                        .push((self.elapsed_sec - t0).max(0.0));
                }
            }
            let min_dmg = ((u64::from(max_hp) * 15) / 100).max(1) as u32;
            let mut eligible: Vec<(PlayerId, u32)> = dmg_map
                .into_iter()
                .filter(|&(pid, d)| d >= min_dmg && self.players.contains_key(&pid))
                .collect();
            eligible.sort_unstable_by_key(|&(pid, _)| pid);
            let eligible_sum: u32 = eligible.iter().map(|&(_, d)| d).sum();

            if eligible_sum > 0 {
                for (pid, d) in eligible {
                    let share = 0.75 * (d as f32 / eligible_sum as f32);
                    let ge = (total_e * share).round();
                    let gt = (total_t * share).round();
                    let gs = (total_s * share).round().max(1.0) as u32;
                    let mut is_hive_p = false;
                    if let Some(p) = self.players.get_mut(&pid) {
                        is_hive_p = p.is_hive;
                        p.score += gs;
                        if self.metrics_enabled && !p.is_hive {
                            self.metrics.score_by_source[3] += u64::from(gs);
                        }
                    }
                    if gt > 0.0 && !is_hive_p {
                        self.grant_trophies(pid, gt);
                        if let Some(tl) = tlog.as_mut() {
                            tl.log_income(pid, 4, gt);
                        }
                    }
                    self.tick_events
                        .energy_grants
                        .push((pid, ge, overcap_mult));
                }
                if let Some(k) = killer_opt {
                    let ge = (total_e * 0.25).round();
                    let gt = (total_t * 0.25).round();
                    let gs = (total_s * 0.25).round().max(1.0) as u32;
                    let mut is_hive_k = false;
                    if let Some(p) = self.players.get_mut(&k) {
                        is_hive_k = p.is_hive;
                        p.score += gs;
                        p.buildings_destroyed += 1;
                        if self.metrics_enabled && !p.is_hive {
                            self.metrics.score_by_source[3] += u64::from(gs);
                        }
                    }
                    if gt > 0.0 && !is_hive_k {
                        self.grant_trophies(k, gt);
                        if let Some(tl) = tlog.as_mut() {
                            tl.log_income(k, 4, gt);
                        }
                    }
                    self.tick_events.energy_grants.push((k, ge, overcap_mult));
                }
            } else if let Some(k) = killer_opt {
                let ge = total_e.round();
                let gt = total_t.round();
                let gs = total_s.round().max(1.0) as u32;
                let mut is_hive_k = false;
                if let Some(p) = self.players.get_mut(&k) {
                    is_hive_k = p.is_hive;
                    p.score += gs;
                    p.buildings_destroyed += 1;
                    if self.metrics_enabled && !p.is_hive {
                        self.metrics.score_by_source[3] += u64::from(gs);
                    }
                }
                if gt > 0.0 && !is_hive_k {
                    self.grant_trophies(k, gt);
                    if let Some(tl) = tlog.as_mut() {
                        tl.log_income(k, 4, gt);
                    }
                }
                self.tick_events.energy_grants.push((k, ge, overcap_mult));
            }
        }

        // W6: Distribute Hive HQ Energy, Essence & Score (75% damage share >=15% max_hp + 25% last-hit)
        let hive_hq_e_cfg = self.config.pve.hive_hq_energy_reward;
        let hive_hq_t_cfg = self.config.pve.hive_hq_trophy_reward;
        let hive_hq_s_cfg = self.config.pve.hive_hq_score_reward;
        for (hq_id, max_hp, killer_opt) in dead_hive_hqs {
            if self.metrics_enabled {
                if let Some(k) = killer_opt {
                    if let Some(kp) = self.players.get(&k) {
                        if !kp.is_hive {
                            self.metrics.time_to_hive_kill_sec.push(kp.survival_sec);
                        }
                    }
                }
            }
            let dmg_map = self.hive_hq_damage.remove(&hq_id).unwrap_or_default();
            let threshold = ((f64::from(max_hp.max(1))) * 0.15).ceil() as u32;
            let eligible: Vec<(PlayerId, u32)> = dmg_map
                .into_iter()
                .filter(|&(pid, dmg)| {
                    dmg >= threshold && !self.players.get(&pid).is_some_and(|p| p.is_hive)
                })
                .collect();
            let elig_sum: u32 = eligible.iter().map(|&(_, d)| d).sum();
            if elig_sum > 0 {
                let pool_e = hive_hq_e_cfg * 0.75;
                let pool_t = hive_hq_t_cfg * 0.75;
                let pool_s = hive_hq_s_cfg * 0.75;
                for (pid, dmg) in eligible {
                    let share = (dmg as f32) / (elig_sum as f32);
                    let ge = (pool_e * share).round();
                    let gt = (pool_t * share).round();
                    let gs = (pool_s * share).round().max(1.0) as u32;
                    if let Some(p) = self.players.get_mut(&pid) {
                        p.score += gs;
                        if self.metrics_enabled && !p.is_hive {
                            self.metrics.score_by_source[3] += u64::from(gs);
                        }
                    }
                    if gt > 0.0 {
                        self.grant_trophies(pid, gt);
                        if let Some(tl) = tlog.as_mut() {
                            tl.log_income(pid, 4, gt);
                        }
                    }
                    self.tick_events
                        .energy_grants
                        .push((pid, ge, overcap_mult));
                }
                if let Some(k) = killer_opt {
                    let ge = (hive_hq_e_cfg * 0.25).round();
                    let gt = (hive_hq_t_cfg * 0.25).round();
                    let gs = (hive_hq_s_cfg * 0.25).round().max(1.0) as u32;
                    let mut is_hive_k = false;
                    if let Some(p) = self.players.get_mut(&k) {
                        is_hive_k = p.is_hive;
                        p.score += gs;
                        p.buildings_destroyed += 1;
                        if self.metrics_enabled && !p.is_hive {
                            self.metrics.score_by_source[3] += u64::from(gs);
                        }
                    }
                    if gt > 0.0 && !is_hive_k {
                        self.grant_trophies(k, gt);
                        if let Some(tl) = tlog.as_mut() {
                            tl.log_income(k, 4, gt);
                        }
                    }
                    self.tick_events.energy_grants.push((k, ge, overcap_mult));
                }
            } else if let Some(k) = killer_opt {
                let ge = hive_hq_e_cfg.round();
                let gt = hive_hq_t_cfg.round();
                let gs = hive_hq_s_cfg.round().max(1.0) as u32;
                let mut is_hive_k = false;
                if let Some(p) = self.players.get_mut(&k) {
                    is_hive_k = p.is_hive;
                    p.score += gs;
                    p.buildings_destroyed += 1;
                    if self.metrics_enabled && !p.is_hive {
                        self.metrics.score_by_source[3] += u64::from(gs);
                    }
                }
                if gt > 0.0 && !is_hive_k {
                    self.grant_trophies(k, gt);
                    if let Some(tl) = tlog.as_mut() {
                        tl.log_income(k, 4, gt);
                    }
                }
                self.tick_events.energy_grants.push((k, ge, overcap_mult));
            }
        }

        let cascade_mult_cfg = self.config.world.cascade_kill_reward_mult;
        let b_energy_refund = self.config.world.building_kill_energy_refund_ratio;
        let hq_energy_min = self.config.world.hq_kill_energy_min;
        let hq_scores = self.config.world.hq_kill_score_by_level;
        let hq_trophies = self.config.world.hq_kill_trophy_base_by_level;
        let hq_vault_share = self.config.world.hq_kill_trophy_vault_share;
        let mod_trophy_e_ratio = self.config.world.module_kill_trophy_energy_ratio;
        let spec_mod_trophy_ratio = self.config.world.special_module_kill_trophy_ratio;
        let node_score = self.config.world.node_kill_score;
        let hive_hq_e = self.config.pve.hive_hq_energy_reward;
        let hive_hq_t = self.config.pve.hive_hq_trophy_reward;
        let hive_hq_s = self.config.pve.hive_hq_score_reward;
        let hive_mod_s = self.config.pve.hive_module_score_reward;

        for (
            k,
            _victim_owner,
            ring,
            bkind,
            invested_cost,
            invested_trophies,
            victim_t,
            is_hive_owner,
            victim_hq,
            is_cascade,
            _wx,
            _wy,
        ) in building_destroyers
        {
            let ring_bonus = if ring >= 3 { ring3_bonus } else { 1.0 };
            let cascade_mult = if is_cascade { cascade_mult_cfg } else { 1.0 };
            let is_hq = bkind == 0;
            if self.metrics_enabled && !is_hive_owner && !is_hq {
                self.metrics.total_modules_destroyed += 1;
                if bkind == 3 {
                    self.metrics.factories_destroyed += 1;
                } else if bkind == 6 {
                    self.metrics.engines_destroyed += 1;
                }
            }
            if self.metrics_enabled && is_hive_owner && is_hq {
                if let Some(kp) = self.players.get(&k) {
                    if !kp.is_hive {
                        self.metrics.time_to_hive_kill_sec.push(kp.survival_sec);
                    }
                }
            }

            let (base_e, base_t, base_s) = if is_hive_owner {
                if is_hq {
                    (hive_hq_e, hive_hq_t, hive_hq_s)
                } else {
                    // W7: Hive generators store small essence (5) as Ring 1 energy-monopoly vaults;
                    // other Hive defense modules grant energy & score only (0 essence).
                    let gen_t = if bkind == 1 { 5.0 } else { 0.0 };
                    (invested_cost * b_energy_refund, gen_t, hive_mod_s)
                }
            } else if is_hq {
                let hq_idx = usize::from(victim_hq.clamp(1, 3) - 1);
                (
                    (invested_cost * b_energy_refund).max(hq_energy_min),
                    hq_trophies[hq_idx] + victim_t * hq_vault_share,
                    hq_scores[hq_idx],
                )
            } else {
                let essence_bonus = if bkind == 5 || bkind == 6 {
                    invested_trophies * spec_mod_trophy_ratio
                } else {
                    0.0
                };
                let mod_score = if bkind == 5 {
                    node_score
                } else {
                    (invested_cost * self.config.world.module_kill_score_mult)
                        .round()
                        .max(1.0)
                };
                (
                    invested_cost * b_energy_refund,
                    invested_cost * mod_trophy_e_ratio + essence_bonus,
                    mod_score,
                )
            };

            let gained_t = (base_t * ring_bonus * cascade_mult).round();
            let gained_e = (base_e * ring_bonus * cascade_mult).round();
            let gained_s = (base_s * ring_bonus * cascade_mult).round().max(1.0) as u32;
            let mut killer_is_hive = false;
            if let Some(p) = self.players.get_mut(&k) {
                killer_is_hive = p.is_hive;
                p.score += gained_s;
                p.buildings_destroyed += 1;
            }
            if self.metrics_enabled && !killer_is_hive {
                let s_idx = if is_hive_owner {
                    3
                } else if is_hq {
                    2
                } else {
                    1
                };
                self.metrics.score_by_source[s_idx] += u64::from(gained_s);
            }
            if gained_t > 0.0 && !killer_is_hive {
                self.grant_trophies(k, gained_t);
                if let Some(tl) = tlog.as_mut() {
                    tl.log_income(k, 4, gained_t);
                }
            }
            self.tick_events
                .energy_grants
                .push((k, gained_e, overcap_mult));
        }

        let mut game_overs = Vec::new();
        for (owner_id, killer_id, fatal_src) in hq_destroyed_owners {
            if let Some(tl) = tlog.as_mut() {
                if let Some(p) = self.players.get(&owner_id) {
                    let sec = self.tick as f32 / f32::from(self.config.world.tick_rate.max(1));
                    let v_ring = self
                        .zones
                        .get(&owner_id)
                        .map(|z| {
                            Self::ring_for_radius_with(
                                (z.x * z.x + z.y * z.y).sqrt(),
                                ring1_r,
                                ring2_r,
                            )
                        })
                        .unwrap_or(1);
                    let v_req = self.equilibrium_radius(owner_id);
                    let k_info = killer_id.and_then(|kid| {
                        self.players.get(&kid).map(|kp| {
                            let k_ring = self
                                .zones
                                .get(&kid)
                                .map(|z| {
                                    Self::ring_for_radius_with(
                                        (z.x * z.x + z.y * z.y).sqrt(),
                                        ring1_r,
                                        ring2_r,
                                    )
                                })
                                .unwrap_or(0);
                            (kid, kp.name.clone(), kp.is_bot, kp.bot_tier, k_ring)
                        })
                    });
                    tl.log_death(
                        self.tick,
                        sec,
                        json!({
                            "pid": owner_id,
                            "name": p.name,
                            "is_bot": p.is_bot,
                            "tier": p.bot_tier,
                            "arch": p.bot_archetype,
                            "spec": 0,
                            "survival_sec": (p.survival_sec * 10.0).round() / 10.0,
                            "score": p.score,
                            "kills": p.kills,
                            "ring": v_ring,
                            "r_eq": v_req.round(),
                            "killer_id": k_info.as_ref().map(|x| x.0),
                            "killer_name": k_info.as_ref().map(|x| x.1.as_str()),
                            "killer_is_bot": k_info.as_ref().map(|x| x.2),
                            "killer_tier": k_info.as_ref().map(|x| x.3),
                            "killer_spec": 0,
                            "killer_ring": k_info.as_ref().map(|x| x.4),
                            "fatal_src": tag_name(fatal_src),
                        }),
                    );
                }
            }
            if let Some(p) = self.players.get(&owner_id) {
                if self.metrics_enabled && !p.is_hive {
                    let v_ring = self
                        .zones
                        .get(&owner_id)
                        .map(|z| {
                            Self::ring_for_radius_with(
                                (z.x * z.x + z.y * z.y).sqrt(),
                                ring1_r,
                                ring2_r,
                            )
                        })
                        .unwrap_or(1);
                    let r_idx = usize::from(v_ring.clamp(1, 3) - 1);
                    self.metrics.pvp_hq_kills_by_ring[r_idx] += 1;

                    let v_idx = usize::from(p.bot_archetype).min(crate::metrics::NUM_BOT_PROFILES - 1);
                    if p.is_bot {
                        self.metrics.profile_deaths[v_idx] += 1;
                        self.metrics.profile_final_scores[v_idx].push(p.score);
                    }
                    if p.hq_level <= 1 {
                        self.metrics.lv1_lifetimes_sec.push(p.survival_sec);
                    }

                    // Classify HQ death cause: [0]=pure drones, [1]=turret base-drop, [2]=combined
                    let dd = p.hq_drone_dmg_taken;
                    let td = p.hq_turret_dmg_taken;
                    let total_d = dd + td;
                    let cause_idx: usize = if total_d > 0 {
                        if td == 0 || dd * 4 >= total_d * 3 {
                            self.metrics.hq_death_causes[0] += 1;
                            0
                        } else if dd == 0 || td * 4 >= total_d * 3 {
                            self.metrics.hq_death_causes[1] += 1;
                            1
                        } else {
                            self.metrics.hq_death_causes[2] += 1;
                            2
                        }
                    } else {
                        0
                    };

                    if let Some(kid) = killer_id {
                        if let Some(kp) = self.players.get(&kid) {
                            if !kp.is_hive {
                                let k_idx = usize::from(kp.bot_archetype)
                                    .min(crate::metrics::NUM_BOT_PROFILES - 1);
                                if kp.is_bot {
                                    self.metrics.profile_kills[k_idx] += 1;
                                    if p.is_bot {
                                        self.metrics.kill_matrix[k_idx][v_idx] += 1;
                                    }
                                }
                                if kp.hq_level > p.hq_level {
                                    self.metrics.cross_ring_kills += 1;
                                    let pair_idx = match (kp.hq_level, p.hq_level) {
                                        (2, 1) => 0,
                                        (3, 2) => 1,
                                        _ => 2,
                                    };
                                    self.metrics.cross_ring_kills_by_pair[pair_idx] += 1;
                                    let c_bin = if cause_idx == 0 { 0 } else { 1 };
                                    self.metrics.cross_ring_kills_by_cause[c_bin] += 1;
                                    if v_ring > p.hq_level {
                                        self.metrics.cross_ring_victim_ventured_out += 1;
                                    } else {
                                        self.metrics.cross_ring_victim_in_home_ring += 1;
                                    }
                                }
                            }
                        }
                    }
                }
                if !p.is_hive {
                    game_overs.push(GameOverEvent {
                        player_id: p.id,
                        user_id: p.user_id,
                        score: p.score,
                        survival_sec: p.survival_sec.round() as u32,
                        kills: p.kills,
                        buildings_destroyed: p.buildings_destroyed,
                        reason: 1,
                    });
                }
            }
            self.remove_player(owner_id);
        }

        self.telemetry = tlog;
        game_overs
    }
}
