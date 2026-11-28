use std::collections::HashMap;

use crate::metrics::BotProfileId;
use crate::types::{PlayerId, Projectile, SquadOrder};

use super::super::hex::beacon_ext_radius;
use super::super::World;
use super::{formation_offset, UnitStepCtx};

impl World {
    /// Outward mass gravity: bases with HQ Lv 2+ are pushed outward into their target ring
    /// (`r >= min_radius_for_hq`), including Node extension disks so Ring 3 wings never overhang Ring 2.
    /// Clears HQ upgrade shield early once target ring is reached.
    pub(in super::super) fn step_mass_gravity(&mut self, dt: f32) {
        let push_speed = self.config.world.gravity_pull_strength;
        let ring1_r = self.config.world.ring1_radius;
        let ring2_r = self.config.world.ring2_radius;
        let map_r = self.config.world.map_radius;

        let mut player_nodes: HashMap<PlayerId, Vec<(f32, f32, f32)>> = HashMap::new();
        for b in &self.buildings {
            if b.kind == 5 && b.hp > 0 {
                player_nodes
                    .entry(b.owner_id)
                    .or_default()
                    .push((b.rel_x, b.rel_y, beacon_ext_radius(b.level)));
            }
        }

        let mut reached_ring: Vec<PlayerId> = Vec::new();
        {
            let players = &self.players;
            for (&pid, z) in &mut self.zones {
                let Some(p) = players.get(&pid) else {
                    continue;
                };
                if p.is_hive {
                    continue;
                }
                let ring_border = match p.hq_level {
                    0 | 1 => 0.0,
                    2 => ring1_r,
                    _ => ring2_r,
                };
                if ring_border <= 0.0 {
                    continue;
                }
                let min_r = (ring_border + z.radius + 60.0).min(map_r - z.radius);
                let d = z.x.hypot(z.y);
                let mut deficit = (min_r - d).max(0.0);

                // Also ensure Node extension disks stay outside the inner ring border
                if let Some(nodes) = player_nodes.get(&pid) {
                    for &(rx, ry, ext_r) in nodes {
                        let node_r = (z.x + rx).hypot(z.y + ry);
                        let node_min_r = ring_border + ext_r + 20.0;
                        let node_def = (node_min_r - node_r).max(0.0);
                        if node_def > deficit {
                            deficit = node_def;
                        }
                    }
                }

                let max_z_r = (map_r - z.radius).max(0.0);
                let max_outward = (max_z_r - d).max(0.0);
                deficit = deficit.min(max_outward);

                if deficit > 0.5 {
                    let (nx, ny) = if d > 0.001 {
                        (z.x / d, z.y / d)
                    } else {
                        let a = (pid as f32) * 1.618;
                        (a.cos(), a.sin())
                    };
                    let step = deficit.min(push_speed * dt);
                    z.x += nx * step;
                    z.y += ny * step;
                    if p.hq_upgrade_shield && (d + step) >= min_r - 1.0 {
                        reached_ring.push(pid);
                    }
                } else if p.hq_upgrade_shield {
                    reached_ring.push(pid);
                }
            }
        }
        for pid in reached_ring {
            if let Some(p) = self.players.get_mut(&pid) {
                p.hq_upgrade_shield = false;
                p.spawn_protection_left = 0.0;
            }
        }
    }

    pub(in super::super) fn step_zone_repulsion(&mut self, dt: f32) {
        let mut keys: Vec<PlayerId> = self.zones.keys().copied().collect();
        keys.sort_unstable();
        let max_step = self.config.world.zone_repulsion_strength * dt;
        let map_r = self.config.world.map_radius;
        let zone_clearance = self.config.world.teleport_zone_clearance;
        let node_clearance = self.config.world.teleport_node_clearance;

        // Collect live Node disks per player for deterministic Node<->HQ and Node<->Node repulsion
        let mut player_nodes: HashMap<PlayerId, Vec<(f32, f32, f32)>> = HashMap::new();
        for b in &self.buildings {
            if b.kind == 5 && b.hp > 0 {
                player_nodes
                    .entry(b.owner_id)
                    .or_default()
                    .push((b.rel_x, b.rel_y, beacon_ext_radius(b.level)));
            }
        }

        let mut disks_a: Vec<(f32, f32, f32, bool)> = Vec::with_capacity(8);
        let mut disks_b: Vec<(f32, f32, f32, bool)> = Vec::with_capacity(8);

        for i in 0..keys.len() {
            for j in (i + 1)..keys.len() {
                let id_a = keys[i];
                let id_b = keys[j];
                let (ax, ay, ar) = {
                    let za = &self.zones[&id_a];
                    (za.x, za.y, za.radius)
                };
                let (bx, by, br) = {
                    let zb = &self.zones[&id_b];
                    (zb.x, zb.y, zb.radius)
                };

                // Quick bounding-sphere reject (max possible reach of HQ + Node wing <= ~520 px)
                let center_d2 = (bx - ax) * (bx - ax) + (by - ay) * (by - ay);
                let has_nodes_a = player_nodes.contains_key(&id_a);
                let has_nodes_b = player_nodes.contains_key(&id_b);
                let broad_r = ar
                    + br
                    + zone_clearance
                    + if has_nodes_a { 340.0 } else { 0.0 }
                    + if has_nodes_b { 340.0 } else { 0.0 };
                if center_d2 >= broad_r * broad_r {
                    continue;
                }

                disks_a.clear();
                disks_a.push((ax, ay, ar, false));
                if let Some(na) = player_nodes.get(&id_a) {
                    for &(rx, ry, ext_r) in na {
                        disks_a.push((ax + rx, ay + ry, ext_r, true));
                    }
                }
                disks_b.clear();
                disks_b.push((bx, by, br, false));
                if let Some(nb) = player_nodes.get(&id_b) {
                    for &(rx, ry, ext_r) in nb {
                        disks_b.push((bx + rx, by + ry, ext_r, true));
                    }
                }

                let mut best_overlap = 0.0_f32;
                let mut best_nx = 1.0_f32;
                let mut best_ny = 0.0_f32;
                for &(dax, day, dar, a_is_node) in &disks_a {
                    for &(dbx, dby, dbr, b_is_node) in &disks_b {
                        let clr = if a_is_node || b_is_node {
                            node_clearance
                        } else {
                            zone_clearance
                        };
                        let min_dist = dar + dbr + clr;
                        let dx = dbx - dax;
                        let dy = dby - day;
                        let d2 = dx * dx + dy * dy;
                        if d2 < min_dist * min_dist {
                            let dist = d2.sqrt();
                            let overlap = min_dist - dist;
                            if overlap > best_overlap {
                                best_overlap = overlap;
                                if dist > 0.001 {
                                    best_nx = dx / dist;
                                    best_ny = dy / dist;
                                } else {
                                    best_nx = 1.0;
                                    best_ny = 0.0;
                                }
                            }
                        }
                    }
                }

                if best_overlap > 0.0 {
                    let push = (best_overlap * 0.5).min(max_step);
                    if let Some(za) = self.zones.get_mut(&id_a) {
                        za.x -= best_nx * push;
                        za.y -= best_ny * push;
                    }
                    if let Some(zb) = self.zones.get_mut(&id_b) {
                        zb.x += best_nx * push;
                        zb.y += best_ny * push;
                    }
                }
            }
        }

        for z in self.zones.values_mut() {
            let max_r = (map_r - z.radius).max(0.0);
            let d2 = z.x * z.x + z.y * z.y;
            if d2 > max_r * max_r {
                let d = d2.sqrt();
                if d > 0.001 {
                    z.x = z.x / d * max_r;
                    z.y = z.y / d * max_r;
                }
            }
        }
    }

    pub(in super::super) fn step_units(&mut self, dt: f32) {
        if self.units.is_empty() {
            return;
        }
        let raider = self.config.unit_fast_stats(0);
        let archer = self.config.unit_fast_stats(1);
        let titan = self.config.unit_fast_stats(2);
        let aggro_r = raider.aggro_range;
        let archer_range = archer.range;
        let raider_r = raider.radius;
        let archer_r = archer.radius;
        let titan_r = titan.radius;

        let mut unit_damage_events: Vec<(usize, u16, PlayerId, u8)> = Vec::new();
        let mut building_damage_events: Vec<(usize, u16, PlayerId, u8)> = Vec::new();
        let mut new_projectiles: Vec<Projectile> = Vec::new();
        let mut pressure_field_deaths: u32 = 0;
        let mut pressure_deaths_by_src: [u32; 3] = [0; 3];
        let mut pressure_deaths_by_profile: [u32; 2] = [0; 2];
        let max_sep_query = titan_r * 2.0 + 6.0;
        let max_b_coll_r = self.config.pve.attractor_radius.max(30.0) + titan_r + 6.0;
        let map_r = self.config.world.map_radius;
        let ring1_r = self.config.world.ring1_radius;
        let ring2_r = self.config.world.ring2_radius;
        let pressure_speed_step = self.config.world.cross_ring_drone_speed_step.clamp(0.0, 0.5);
        let pressure_dps_per_tier = self.config.world.cross_ring_drone_dps_per_tier.max(0.0);
        let cur_tick = self.tick;
        let kb_damp = (-6.5 * dt).exp();

        let mut squad_counters: HashMap<(PlayerId, u8), u16> = HashMap::new();

        {
            let ctx = UnitStepCtx {
                aggro_r,
                players: &self.players,
                grid: &self.unit_grid,
                b_grid: &self.building_grid,
                unit_snapshot: &self.unit_world_snap,
                building_snapshot: &self.building_world_snap,
            };
            let zones = &self.zones;
            let units = &mut self.units;

            for (i, u) in units.iter_mut().enumerate() {
                if u.hp == 0 {
                    continue;
                }
                if u.attack_cooldown_left > 0.0 {
                    u.attack_cooldown_left = (u.attack_cooldown_left - dt).max(0.0);
                }

                let (owner_is_bot, owner_is_hive, owner_hq_lvl, owner_arch, raw_order) =
                    if u.owner_id != 0 {
                        ctx.players
                            .get(&u.owner_id)
                            .map(|p| {
                                let ord = if u.squad > 0 {
                                    p.squads.get(&u.squad).copied()
                                } else {
                                    p.base_rally
                                };
                                (p.is_bot, p.is_hive, p.hq_level, p.bot_archetype, ord)
                            })
                            .unwrap_or((false, false, 1, 0, None))
                    } else {
                        (false, false, 1, 0, None)
                    };

                if u.is_reinforce && u.squad == 0 {
                    u.is_reinforce = false;
                }

                // Gradient cross-ring pressure field: tier_diff = owner_hq_level - drone_ring
                let tier_diff = if !owner_is_hive && owner_hq_lvl >= 2 {
                    let drone_ring = Self::ring_for_radius_with(u.x.hypot(u.y), ring1_r, ring2_r);
                    owner_hq_lvl.saturating_sub(drone_ring)
                } else {
                    0
                };
                if tier_diff > 0 && pressure_dps_per_tier > 0.0 {
                    let dps_pct = pressure_dps_per_tier * f32::from(tier_diff);
                    u.regen_accum += f32::from(u.max_hp) * dps_pct * dt;
                    if u.regen_accum >= 1.0 {
                        let dmg = u.regen_accum.floor() as u16;
                        u.regen_accum -= f32::from(dmg);
                        u.hp = u.hp.saturating_sub(dmg);
                        if u.hp == 0 {
                            u.last_hit_by = None;
                            pressure_field_deaths += 1;
                            let src_idx = if u.squad == 0 {
                                0
                            } else if u.is_reinforce {
                                2
                            } else {
                                1
                            };
                            pressure_deaths_by_src[src_idx] += 1;
                            let prof_idx =
                                if owner_is_bot && owner_arch == BotProfileId::BorderBully as u8 {
                                    0
                                } else {
                                    1
                                };
                            pressure_deaths_by_profile[prof_idx] += 1;
                            continue;
                        }
                    }
                } else {
                    u.regen_accum = 0.0;
                }

                let (unit_base_speed, unit_base_dmg, unit_cd, attack_range, is_ranged, my_r) =
                    match u.kind {
                        1 => (
                            archer.speed,
                            archer.damage,
                            archer.attack_cooldown_sec,
                            archer_range,
                            true,
                            archer_r,
                        ),
                        2 => (
                            titan.speed,
                            titan.damage,
                            titan.attack_cooldown_sec,
                            0.0,
                            false,
                            titan_r,
                        ),
                        _ => (
                            raider.speed,
                            raider.damage,
                            raider.attack_cooldown_sec,
                            0.0,
                            false,
                            raider_r,
                        ),
                    };

                let speed = if tier_diff > 0 {
                    let mult = (1.0 - pressure_speed_step * f32::from(tier_diff)).max(0.50);
                    unit_base_speed * mult
                } else {
                    unit_base_speed
                };
                let damage = unit_base_dmg.round() as u16;

                let squad_order = raw_order.map(|o| {
                    let c = squad_counters.entry((u.owner_id, u.squad)).or_insert(0);
                    let slot = *c;
                    *c += 1;
                    let (slot_ox, slot_oy) = formation_offset(slot);
                    SquadOrder {
                        target_x: o.target_x + slot_ox,
                        target_y: o.target_y + slot_oy,
                    }
                });
                let strict_manual = squad_order.is_some() && !owner_is_bot;
                let at_manual_target = strict_manual
                    && raw_order.is_some_and(|o| {
                        let dx = o.target_x - u.x;
                        let dy = o.target_y - u.y;
                        dx * dx + dy * dy <= 150.0 * 150.0
                    });
                let dist_to_order_sq = squad_order.map(|o| {
                    let dx = o.target_x - u.x;
                    let dy = o.target_y - u.y;
                    dx * dx + dy * dy
                });
                if u.is_reinforce && dist_to_order_sq.is_some_and(|d2| d2 <= 160.0 * 160.0) {
                    u.is_reinforce = false;
                }
                let hold_course =
                    strict_manual || dist_to_order_sq.is_some_and(|d2| d2 > 85.0 * 85.0);

                let unit_hit_r = if is_ranged {
                    attack_range
                } else {
                    my_r * 2.0 + 4.5
                };

                let target = Self::find_unit_target_cached(
                    cur_tick,
                    i,
                    u,
                    &ctx,
                    raw_order,
                    squad_order,
                    strict_manual,
                    at_manual_target,
                    hold_course,
                    is_ranged,
                    attack_range,
                    my_r,
                    unit_hit_r,
                );

                let (mut vx, mut vy) = Self::resolve_unit_combat(
                    u,
                    &target,
                    speed,
                    damage,
                    unit_cd,
                    attack_range,
                    is_ranged,
                    my_r,
                    unit_hit_r,
                    &mut new_projectiles,
                    &mut unit_damage_events,
                    &mut building_damage_events,
                );

                let min_safe_r = if !owner_is_hive && owner_hq_lvl >= 2 {
                    if owner_hq_lvl == 2 {
                        ring1_r
                    } else {
                        ring2_r
                    }
                } else {
                    0.0
                };

                if target.hold_course {
                    if let Some(order) = squad_order {
                        let d2 = dist_to_order_sq.unwrap_or(0.0);
                        if d2 > 64.0 {
                            let dist = d2.sqrt();
                            let slow = (dist / 24.0).clamp(0.25, 1.0);
                            let (dir_x, dir_y) = Self::polar_move_dir(
                                u.x,
                                u.y,
                                order.target_x,
                                order.target_y,
                                min_safe_r,
                            );
                            vx = dir_x * speed * slow;
                            vy = dir_y * speed * slow;
                        }
                    }
                } else if target.unit.is_none() && target.building.is_none() && u.owner_id != 0 {
                    if let Some(order) = squad_order {
                        let d2 = dist_to_order_sq.unwrap_or(0.0);
                        if d2 > 64.0 {
                            let dist = d2.sqrt();
                            let slow = (dist / 24.0).clamp(0.25, 1.0);
                            let (dir_x, dir_y) = Self::polar_move_dir(
                                u.x,
                                u.y,
                                order.target_x,
                                order.target_y,
                                min_safe_r,
                            );
                            vx = dir_x * speed * slow;
                            vy = dir_y * speed * slow;
                        }
                    } else if let Some(z) = zones.get(&u.owner_id) {
                        let charging_tp = u.squad == 0
                            && ctx
                                .players
                                .get(&u.owner_id)
                                .is_some_and(|p| p.pending_teleport.is_some());
                        if !charging_tp {
                            let orbit_r = z.radius + 14.0 + ((u.id % 3) as f32) * 10.0;
                            let rx = u.x - z.x;
                            let ry = u.y - z.y;
                            let dist = (rx * rx + ry * ry).sqrt();
                            let (nx, ny) = if dist > 0.001 {
                                (rx / dist, ry / dist)
                            } else {
                                let a = (u.id as f32) * 1.1;
                                (a.cos(), a.sin())
                            };
                            let tx = -ny;
                            let ty = nx;
                            let radial_err = ((orbit_r - dist) / 48.0).clamp(-1.0, 1.0);
                            let tang_weight = if (dist - orbit_r).abs() > 75.0 {
                                0.25
                            } else {
                                1.0
                            };
                            let dir_x = nx * radial_err + tx * tang_weight;
                            let dir_y = ny * radial_err + ty * tang_weight;
                            let dlen = (dir_x * dir_x + dir_y * dir_y).sqrt();
                            let patrol_speed = speed * 0.78;
                            if dlen > 0.001 {
                                vx = (dir_x / dlen) * patrol_speed;
                                vy = (dir_y / dlen) * patrol_speed;
                            }
                            // Clamp garrison patrol orbit to r >= min_ring_r + 15 px so idle garrison
                            // never burns passively in the lower-ring pressure field.
                            if min_safe_r > 0.0 {
                                let safe_r = min_safe_r + 15.0;
                                let next_r = (u.x + vx * dt).hypot(u.y + vy * dt);
                                if next_r < safe_r {
                                    let ur = u.x.hypot(u.y).max(0.001);
                                    let out_x = u.x / ur;
                                    let out_y = u.y / ur;
                                    let rad_v = vx * out_x + vy * out_y;
                                    if ur < safe_r {
                                        let min_out = patrol_speed * 0.65;
                                        if rad_v < min_out {
                                            let add = min_out - rad_v;
                                            vx += out_x * add;
                                            vy += out_y * add;
                                        }
                                    } else if rad_v < 0.0 {
                                        vx -= out_x * rad_v;
                                        vy -= out_y * rad_v;
                                    }
                                }
                            }
                        }
                    }
                }

                let kb_len2 =
                    u.knockback_vx * u.knockback_vx + u.knockback_vy * u.knockback_vy;
                if kb_len2 > 360.0 * 360.0 {
                    let kb_len = kb_len2.sqrt();
                    u.knockback_vx = (u.knockback_vx / kb_len) * 360.0;
                    u.knockback_vy = (u.knockback_vy / kb_len) * 360.0;
                }

                u.vx = vx + u.knockback_vx;
                u.vy = vy + u.knockback_vy;
                u.x += u.vx * dt;
                u.y += u.vy * dt;

                Self::resolve_unit_collisions(
                    i,
                    u,
                    &ctx,
                    my_r,
                    max_sep_query,
                    max_b_coll_r,
                    strict_manual,
                );

                u.knockback_vx *= kb_damp;
                u.knockback_vy *= kb_damp;

                let max_r = (map_r - my_r).max(0.0);
                let d2 = u.x * u.x + u.y * u.y;
                if d2 > max_r * max_r {
                    let d = d2.sqrt();
                    if d > 0.001 {
                        u.x = u.x / d * max_r;
                        u.y = u.y / d * max_r;
                    }
                }
            }
        }

        if self.metrics_enabled && pressure_field_deaths > 0 {
            self.metrics.pressure_field_drone_deaths += pressure_field_deaths;
            for idx in 0..3 {
                self.metrics.pressure_field_deaths_by_src[idx] += pressure_deaths_by_src[idx];
            }
            for idx in 0..2 {
                self.metrics.pressure_field_deaths_by_profile[idx] +=
                    pressure_deaths_by_profile[idx];
            }
        }
        if !new_projectiles.is_empty() {
            for p in &mut new_projectiles {
                p.id = self.alloc_entity_id();
            }
            self.projectiles.extend(new_projectiles);
        }

        self.apply_unit_damage_events(unit_damage_events, building_damage_events);
    }
}
