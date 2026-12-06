use std::collections::{HashMap, HashSet};

use crate::metrics::BotProfileId;
use crate::types::{PlayerId, Projectile};

use super::super::hex::polar_move_dir;
use super::super::World;
use super::targeting::steer_around_buildings;
use super::{BuildingTarget, UnitStepCtx, ORDER_ENGAGE_R, ORDER_LEASH_R};

const PATROL_CLOSE_MARGIN: f32 = 45.0;
const PATROL_DEFENSE_MARGIN: f32 = 385.0;
const ACTIVE_ATTACK_WINDOW_SEC: f32 = 2.2;

impl World {
    /// Computes base movement speed from live Engines (kind 6) and total base mass.
    /// Returns 0.0 when no live Engines exist; capped at `max_base_speed`.
    pub fn base_speed_of(&self, player_id: PlayerId) -> f32 {
        let mut mass = 0.0_f32;
        let mut thrust = 0.0_f32;
        for b in &self.buildings {
            if b.owner_id != player_id || b.hp == 0 {
                continue;
            }
            if let Some(lvl) = self
                .config
                .building_by_kind(b.kind)
                .and_then(|c| c.levels.get(usize::from(b.level.saturating_sub(1))))
            {
                mass += lvl.mass;
                if b.kind == 6 {
                    thrust += lvl.thrust;
                }
            }
        }
        if thrust <= 0.0 {
            0.0
        } else {
            (thrust / mass.max(1.0)).min(self.config.world.max_base_speed)
        }
    }

    /// Moves bases equipped with Engines (kind 6) toward `base_move_target` or `base_focus_building_id`
    /// while respecting ring boundaries (cannot fly into forbidden lower rings).
    pub(in super::super) fn step_engine_movement(&mut self, dt: f32) {
        let mut keys: Vec<PlayerId> = self.zones.keys().copied().collect();
        keys.sort_unstable();
        let map_r = self.config.world.map_radius;
        let turret_cfg = self.config.building_by_kind(2).cloned();
        // (old_zx, old_zy, zone_r, dx, dy) for rigidly carrying attached patrolling drones with the base
        let mut engine_moved: HashMap<PlayerId, (f32, f32, f32, f32, f32)> = HashMap::new();

        for pid in keys {
            let Some(p) = self.players.get(&pid) else {
                continue;
            };
            if p.is_hive || p.pending_teleport.is_some() {
                continue;
            }
            let focus_id = p.base_focus_building_id;
            let move_target = p.base_move_target;
            if focus_id == 0 && move_target.is_none() {
                continue;
            }
            let hq_lvl = p.hq_level;
            let speed = self.base_speed_of(pid);
            if speed <= 0.0 {
                continue;
            }

            let Some((zx, zy, zr)) = self.zones.get(&pid).map(|z| (z.x, z.y, z.radius)) else {
                continue;
            };

            let (tx, ty, stop_dist) = if focus_id != 0 {
                let Some((f_owner, f_rx, f_ry)) = self
                    .buildings
                    .iter()
                    .find(|b| b.id == focus_id && b.hp > 0 && b.owner_id != pid)
                    .map(|b| (b.owner_id, b.rel_x, b.rel_y))
                else {
                    if let Some(pl) = self.players.get_mut(&pid) {
                        pl.base_focus_building_id = 0;
                    }
                    continue;
                };
                let (fx, fy) = if f_owner == 0 {
                    (f_rx, f_ry)
                } else if let Some(fz) = self.zones.get(&f_owner) {
                    (fz.x + f_rx, fz.y + f_ry)
                } else {
                    continue;
                };
                // Desired approach distance: front turrets at ~85% of their max range from focus building
                let max_t_range = self
                    .buildings
                    .iter()
                    .filter(|b| b.owner_id == pid && b.kind == 2 && b.hp > 0)
                    .filter_map(|b| {
                        turret_cfg
                            .as_ref()
                            .and_then(|c| c.levels.get((b.level as usize).saturating_sub(1)))
                            .map(|l| l.range)
                    })
                    .fold(0.0_f32, f32::max);
                let front_reach = if max_t_range > 0.0 {
                    zr + max_t_range * 0.85 - 28.0
                } else {
                    zr + 120.0
                };
                (fx, fy, front_reach.max(zr + 50.0))
            } else if let Some((mx, my)) = move_target {
                (mx, my, 6.0)
            } else {
                continue;
            };

            // Clamp target point to r >= min_radius_for_hq so pursuing a lower-ring enemy
            // glides along our ring's inner border rather than stalling against the boundary.
            let min_r = self.min_radius_for_hq(hq_lvl, zr);
            let max_r = (map_r - zr).max(0.0);
            let t_r = tx.hypot(ty);
            let (tx, ty) = if min_r > 0.0 && t_r < min_r {
                if t_r > 0.001 {
                    (tx / t_r * min_r, ty / t_r * min_r)
                } else {
                    let cur_r = zx.hypot(zy).max(0.001);
                    (zx / cur_r * min_r, zy / cur_r * min_r)
                }
            } else {
                (tx, ty)
            };

            let dx = tx - zx;
            let dy = ty - zy;
            let dist = dx.hypot(dy);
            if dist <= stop_dist {
                if focus_id == 0 {
                    if let Some(pl) = self.players.get_mut(&pid) {
                        pl.base_move_target = None;
                    }
                }
                continue;
            }

            let step = (dist - stop_dist).min(speed * dt);
            let mut nx = zx + (dx / dist) * step;
            let mut ny = zy + (dy / dist) * step;

            // Never allow flying into a forbidden lower ring (or outside map)
            let cur_r = zx.hypot(zy);
            let new_r = nx.hypot(ny);
            if min_r > 0.0 && new_r < min_r && new_r > 0.001 {
                let floor_r = if cur_r >= min_r - 1.0 { min_r } else { cur_r };
                if new_r < floor_r {
                    nx = nx / new_r * floor_r;
                    ny = ny / new_r * floor_r;
                }
            }
            let clamped_r = nx.hypot(ny);
            if clamped_r > max_r && clamped_r > 0.001 {
                nx = nx / clamped_r * max_r;
                ny = ny / clamped_r * max_r;
            }

            let mdx = nx - zx;
            let mdy = ny - zy;
            if let Some(z) = self.zones.get_mut(&pid) {
                z.x = nx;
                z.y = ny;
            }
            if mdx.abs() > 1e-4 || mdy.abs() > 1e-4 {
                engine_moved.insert(pid, (zx, zy, zr, mdx, mdy));
            }
        }
        self.carry_attached_patrol_drones(&engine_moved);
    }

    /// Rigidly translates ONLY drones that are currently patrolling/attached to the base
    /// (squad == 0, not aggroed `target_id == 0`, no base_rally, and within the patrol orbit radius).
    /// Combat squads, aggroed drones, and drones flying elsewhere are never affected.
    fn carry_attached_patrol_drones(
        &mut self,
        moved_bases: &HashMap<PlayerId, (f32, f32, f32, f32, f32)>,
    ) {
        if moved_bases.is_empty() {
            return;
        }
        let clamp_r = (self.config.world.map_radius - 16.0).max(0.0);
        let clamp_r2 = clamp_r * clamp_r;
        let players = &self.players;
        for u in &mut self.units {
            if u.hp == 0 || u.squad != 0 || u.target_id != 0 {
                continue;
            }
            let Some(&(old_zx, old_zy, zr, dx, dy)) = moved_bases.get(&u.owner_id) else {
                continue;
            };
            if players
                .get(&u.owner_id)
                .is_some_and(|p| p.base_rally.is_some())
            {
                continue;
            }
            let attach_r = zr + 120.0;
            let rel_x = u.x - old_zx;
            let rel_y = u.y - old_zy;
            if rel_x * rel_x + rel_y * rel_y > attach_r * attach_r {
                continue;
            }
            u.x += dx;
            u.y += dy;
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

    /// Outward mass gravity: bases with HQ Lv 2+ are pushed outward into their target ring
    /// (`r >= min_radius_for_hq`), including Node extension disks so Ring 3 wings never overhang Ring 2.
    /// Clears HQ upgrade shield early once target ring is reached.
    pub(in super::super) fn step_mass_gravity(&mut self, dt: f32) {
        let push_speed = self.config.world.gravity_pull_strength;
        let ring1_r = self.config.world.ring1_radius;
        let ring2_r = self.config.world.ring2_radius;
        let map_r = self.config.world.map_radius;

        let ext_r = self.beacon_ext_radius();
        let ring_margin = self.config.world.ring_margin;
        let mut player_nodes: HashMap<PlayerId, Vec<(f32, f32, f32)>> = HashMap::new();
        for b in &self.buildings {
            if b.kind == 5 && b.hp > 0 {
                player_nodes
                    .entry(b.owner_id)
                    .or_default()
                    .push((b.rel_x, b.rel_y, ext_r));
            }
        }

        let mut reached_ring: Vec<PlayerId> = Vec::new();
        let mut pushed_bases: HashMap<PlayerId, (f32, f32, f32, f32, f32)> = HashMap::new();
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
                let min_r = (ring_border + z.radius + ring_margin).min(map_r - z.radius);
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
                    let dx = nx * step;
                    let dy = ny * step;
                    let old_zx = z.x;
                    let old_zy = z.y;
                    z.x += dx;
                    z.y += dy;
                    pushed_bases.insert(pid, (old_zx, old_zy, z.radius, dx, dy));
                    if p.hq_upgrade_shield && (d + step) >= min_r - 1.0 {
                        reached_ring.push(pid);
                    }
                } else if p.hq_upgrade_shield {
                    reached_ring.push(pid);
                }
            }
        }
        self.carry_attached_patrol_drones(&pushed_bases);
        for pid in reached_ring {
            if let Some(p) = self.players.get_mut(&pid) {
                p.hq_upgrade_shield = false;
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

        let ext_r = self.beacon_ext_radius();
        // Collect live Node disks per player for deterministic Node<->HQ and Node<->Node repulsion
        let mut player_nodes: HashMap<PlayerId, Vec<(f32, f32, f32)>> = HashMap::new();
        for b in &self.buildings {
            if b.kind == 5 && b.hp > 0 {
                player_nodes
                    .entry(b.owner_id)
                    .or_default()
                    .push((b.rel_x, b.rel_y, ext_r));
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

        let players = &self.players;
        let ring1_r = self.config.world.ring1_radius;
        let ring2_r = self.config.world.ring2_radius;
        for (&pid, z) in &mut self.zones {
            let max_r = (map_r - z.radius).max(0.0);
            let d2 = z.x * z.x + z.y * z.y;
            if d2 > max_r * max_r {
                let d = d2.sqrt();
                if d > 0.001 {
                    z.x = z.x / d * max_r;
                    z.y = z.y / d * max_r;
                }
            } else if let Some(p) = players.get(&pid) {
                if !p.is_hive && !p.hq_upgrade_shield && p.hq_level >= 2 {
                    let ring_border = if p.hq_level == 2 { ring1_r } else { ring2_r };
                    let min_r = (ring_border + z.radius + 60.0).min(max_r);
                    if d2 < min_r * min_r {
                        let d = d2.sqrt();
                        if d > 0.001 {
                            z.x = z.x / d * min_r;
                            z.y = z.y / d * min_r;
                        }
                    }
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

        // Precompute circular shields for all currently protected zones so enemy drones physically bounce off them
        let shielded_zones: Vec<(PlayerId, f32, f32, f32)> = self
            .zones
            .iter()
            .filter_map(|(&z_pid, z)| {
                self.players
                    .get(&z_pid)
                    .filter(|p| p.spawn_protection_left > 0.0)
                    .map(|_| (z_pid, z.x, z.y, z.radius + 18.0))
            })
            .collect();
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
        let raider_fort_mult = self.config.world.raider_fortified_dmg_mult.clamp(0.1, 2.0);
        let raider_gen_mult = self.config.world.raider_generator_dmg_mult.clamp(0.1, 3.0);
        let cur_tick = self.tick;
        let kb_damp = (-6.5 * dt).exp();

        let mut squad_counters: HashMap<(PlayerId, u8), u16> = HashMap::new();
        let elapsed_sec = self.elapsed_sec;

        // Precompute dynamic enclosing circle `(cx, cy, radius)` for every live base
        // (used both for garrison patrol orbits and target-bypass perimeter steering).
        let mut garrison_owners: HashSet<PlayerId> = HashSet::new();
        for u in &self.units {
            if u.hp > 0 && u.owner_id != 0 && u.squad == 0 {
                garrison_owners.insert(u.owner_id);
            }
        }
        let zone_pids: Vec<PlayerId> = self.zones.keys().copied().collect();
        let mut base_patrol_circles: HashMap<PlayerId, (f32, f32, f32)> =
            HashMap::with_capacity(zone_pids.len());
        for pid in zone_pids {
            if let Some(circle) = self.base_bounding_circle(pid) {
                base_patrol_circles.insert(pid, circle);
            }
        }

        let unit_hostile_to: Vec<PlayerId> = self
            .units
            .iter()
            .map(|u| {
                if u.hp == 0 || u.owner_id == 0 {
                    return 0;
                }
                let live_target_owner = if u.target_id != 0 {
                    if u.target_is_building {
                        self.building_world_snap
                            .get(u.target_idx)
                            .and_then(|s| *s)
                            .filter(|b| b.0 == u.target_id && b.5 > 0)
                            .map(|b| b.1)
                            .unwrap_or(0)
                    } else {
                        self.unit_world_snap
                            .get(u.target_idx)
                            .filter(|s| s.0 == u.target_id && s.4 > 0)
                            .map(|s| s.1)
                            .unwrap_or(0)
                    }
                } else {
                    0
                };
                if live_target_owner != 0 && live_target_owner != u.owner_id {
                    return live_target_owner;
                }
                if u.last_attack_target_owner != 0
                    && u.last_attack_target_owner != u.owner_id
                    && (elapsed_sec - u.last_attack_elapsed) <= ACTIVE_ATTACK_WINDOW_SEC
                {
                    return u.last_attack_target_owner;
                }
                0
            })
            .collect();

        let building_shooting_owner: Vec<PlayerId> = self
            .buildings
            .iter()
            .map(|b| {
                if b.hp > 0
                    && b.kind == 2
                    && b.last_fire_target_owner != 0
                    && b.last_fire_target_owner != b.owner_id
                    && (elapsed_sec - b.last_fire_elapsed) <= ACTIVE_ATTACK_WINDOW_SEC
                {
                    b.last_fire_target_owner
                } else {
                    0
                }
            })
            .collect();

        // Resolve squad focus_building_id once per player/squad per tick (and clear dead focus IDs).
        let mut focus_targets: HashMap<(PlayerId, u8), BuildingTarget> = HashMap::new();
        for (&pid, p) in &mut self.players {
            if p.is_hive {
                continue;
            }
            for (&sid, ord) in &mut p.squads {
                if ord.focus_building_id != 0 {
                    if let Some((bi, (fb_id, f_owner, fx, fy, f_br, _f_hp, f_kind))) = self
                        .building_world_snap
                        .iter()
                        .enumerate()
                        .filter_map(|(idx, s)| s.map(|b| (idx, b)))
                        .find(|(_, b)| b.0 == ord.focus_building_id && b.5 > 0 && b.1 != pid)
                    {
                        ord.target_x = fx;
                        ord.target_y = fy;
                        focus_targets.insert((pid, sid), (fb_id, bi, f_owner, fx, fy, f_br, f_kind));
                    } else {
                        ord.focus_building_id = 0;
                    }
                }
            }
        }

        let mut garrison_alerts: HashMap<PlayerId, Vec<(f32, f32)>> = HashMap::new();
        let mut hostile_turret_senders: HashSet<(PlayerId, PlayerId)> = HashSet::new();
        let ring1_r2 = ring1_r * ring1_r;
        for (&def_pid, &(pcx, pcy, p_base_r)) in &base_patrol_circles {
            if !garrison_owners.contains(&def_pid) {
                continue;
            }
            let def_is_hive = self.players.get(&def_pid).is_some_and(|p| p.is_hive);
            let close_margin = if def_is_hive { 120.0 } else { PATROL_CLOSE_MARGIN };
            let inner_r2 = (p_base_r + close_margin).powi(2);
            let def_r = p_base_r + PATROL_DEFENSE_MARGIN;
            let def_r2 = def_r * def_r;

            self.unit_grid.for_each_in_radius(pcx, pcy, def_r, |other_i, ox, oy, _| {
                let Some(&(_, other_owner, _, _, other_hp, _, _)) = self.unit_world_snap.get(other_i)
                else {
                    return;
                };
                if other_hp == 0 || other_owner == def_pid {
                    return;
                }
                if def_is_hive && (other_owner == 0 || ox * ox + oy * oy >= ring1_r2) {
                    return;
                }
                if !def_is_hive
                    && other_owner != 0
                    && self
                        .players
                        .get(&other_owner)
                        .is_some_and(|p| p.spawn_protection_left > 0.0)
                {
                    return;
                }
                let dx = ox - pcx;
                let dy = oy - pcy;
                let d2 = dx * dx + dy * dy;
                if d2 > def_r2 {
                    return;
                }
                if d2 <= inner_r2 || unit_hostile_to.get(other_i).copied().unwrap_or(0) == def_pid {
                    garrison_alerts.entry(def_pid).or_default().push((ox, oy));
                }
            });

            if def_is_hive {
                continue;
            }

            self.building_grid
                .for_each_in_radius(pcx, pcy, def_r + 40.0, |bi, bx, by, _| {
                    if building_shooting_owner.get(bi).copied().unwrap_or(0) != def_pid {
                        return;
                    }
                    let Some(Some((_, b_owner, _, _, br, bhp, _))) =
                        self.building_world_snap.get(bi).copied()
                    else {
                        return;
                    };
                    if bhp == 0 || b_owner == def_pid {
                        return;
                    }
                    if b_owner != 0
                        && self
                            .players
                            .get(&b_owner)
                            .is_some_and(|p| p.spawn_protection_left > 0.0)
                    {
                        return;
                    }
                    let lim = def_r + br;
                    let dx = bx - pcx;
                    let dy = by - pcy;
                    let d2 = dx * dx + dy * dy;
                    if d2 > lim * lim {
                        return;
                    }
                    hostile_turret_senders.insert((def_pid, b_owner));
                    garrison_alerts.entry(def_pid).or_default().push((bx, by));
                });
        }

        {
            let ctx = UnitStepCtx {
                aggro_r,
                map_r,
                ring1_r2,
                players: &self.players,
                grid: &self.unit_grid,
                b_grid: &self.building_grid,
                unit_snapshot: &self.unit_world_snap,
                building_snapshot: &self.building_world_snap,
                base_patrol_circles: &base_patrol_circles,
                unit_hostile_to: &unit_hostile_to,
                building_shooting_owner: &building_shooting_owner,
                hostile_turret_senders: &hostile_turret_senders,
                focus_targets: &focus_targets,
                shielded_zones: &shielded_zones,
            };
            let zones = &self.zones;
            let units = &mut self.units;

            // Count live garrison and combat squad drones per owner for even orbital distribution.
            let mut garrison_counts: HashMap<PlayerId, u32> = HashMap::new();
            let mut garrison_slots: HashMap<PlayerId, u32> = HashMap::new();
            let mut squad_totals: HashMap<(PlayerId, u8), u16> = HashMap::new();
            for u in units.iter() {
                if u.hp == 0 || u.owner_id == 0 {
                    continue;
                }
                if u.squad == 0 {
                    *garrison_counts.entry(u.owner_id).or_insert(0) += 1;
                } else {
                    *squad_totals.entry((u.owner_id, u.squad)).or_insert(0) += 1;
                }
            }

            for (i, u) in units.iter_mut().enumerate() {
                if u.hp == 0 {
                    continue;
                }
                if u.attack_cooldown_left > 0.0 {
                    u.attack_cooldown_left = (u.attack_cooldown_left - dt).max(0.0);
                }

                let (owner_is_bot, owner_is_hive, owner_hq_lvl, owner_arch, owner_in_transfer, raw_order) =
                    if u.owner_id != 0 {
                        ctx.players
                            .get(&u.owner_id)
                            .map(|p| {
                                let ord = if u.squad > 0 {
                                    p.squads.get(&u.squad).copied()
                                } else {
                                    p.base_rally
                                };
                                (
                                    p.is_bot,
                                    p.is_hive,
                                    p.hq_level,
                                    p.bot_archetype,
                                    p.hq_upgrade_shield,
                                    ord,
                                )
                            })
                            .unwrap_or((false, false, 1, 0, false, None))
                    } else {
                        (false, false, 1, 0, false, None)
                    };

                if u.is_reinforce && u.squad == 0 {
                    u.is_reinforce = false;
                }

                // Gradient cross-ring pressure field: disabled while owner's base is transferring rings after HQ upgrade
                let tier_diff = if !owner_is_hive && !owner_in_transfer && owner_hq_lvl >= 2 {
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

                let unit_stats = match u.kind {
                    1 => &archer,
                    2 => &titan,
                    _ => &raider,
                };
                let (unit_base_speed, unit_base_dmg, unit_cd, attack_range, is_ranged, my_r) =
                    if u.kind == 1 {
                        (
                            unit_stats.speed,
                            unit_stats.damage,
                            unit_stats.attack_cooldown_sec,
                            archer_range,
                            true,
                            archer_r,
                        )
                    } else {
                        (
                            unit_stats.speed,
                            unit_stats.damage,
                            unit_stats.attack_cooldown_sec,
                            0.0,
                            false,
                            if u.kind == 2 { titan_r } else { raider_r },
                        )
                    };

                let speed = if tier_diff > 0 {
                    let mult = (1.0 - pressure_speed_step * f32::from(tier_diff)).max(0.50);
                    unit_base_speed * mult
                } else {
                    unit_base_speed
                };
                let unit_aggro_r = unit_stats.aggro_range;
                let damage = unit_base_dmg.round() as u16;

                let raw_order = if owner_is_hive {
                    raw_order.map(|mut o| {
                        if o.focus_building_id != 0 {
                            if let Some((_, _, fx, fy, _, fhp, _)) = ctx
                                .building_snapshot
                                .iter()
                                .flatten()
                                .copied()
                                .find(|b| b.0 == o.focus_building_id)
                            {
                                if fhp > 0 {
                                    o.target_x = fx;
                                    o.target_y = fy;
                                }
                            }
                        }
                        o
                    })
                } else {
                    raw_order
                };

                let mut squad_slot = 0_u16;
                if raw_order.is_some() {
                    let c = squad_counters.entry((u.owner_id, u.squad)).or_insert(0);
                    squad_slot = *c;
                    *c += 1;
                }
                let has_focus_building = raw_order.is_some_and(|o| o.focus_building_id != 0);
                let dist_to_order_sq = raw_order.map(|o| {
                    let dx = o.target_x - u.x;
                    let dy = o.target_y - u.y;
                    dx * dx + dy * dy
                });
                if u.is_reinforce && dist_to_order_sq.is_some_and(|d2| d2 <= 160.0 * 160.0) {
                    u.is_reinforce = false;
                }
                let hold_course = if has_focus_building {
                    false
                } else if let Some(d2) = dist_to_order_sq {
                    if u.target_id != 0 {
                        d2 > ORDER_LEASH_R * ORDER_LEASH_R
                    } else {
                        d2 > ORDER_ENGAGE_R * ORDER_ENGAGE_R
                    }
                } else {
                    false
                };

                let unit_hit_r = if is_ranged {
                    attack_range
                } else {
                    my_r * 2.0 + 4.5
                };

                // Recalled drones fly straight back to their home base without re-aggroing along the way.
                let returning_home = u.squad == 0
                    && u.target_id == 0
                    && raw_order.is_none()
                    && base_patrol_circles.get(&u.owner_id).is_some_and(|&(bcx, bcy, br)| {
                        let dx = u.x - bcx;
                        let dy = u.y - bcy;
                        let home_r = if garrison_alerts.contains_key(&u.owner_id) {
                            br + PATROL_DEFENSE_MARGIN
                        } else {
                            br + 95.0
                        };
                        dx * dx + dy * dy > home_r * home_r
                    });
                // While charging teleport, garrison drones pull into the base without re-aggroing.
                let charging_tp = u.squad == 0
                    && ctx
                        .players
                        .get(&u.owner_id)
                        .is_some_and(|p| p.pending_teleport.is_some());
                // Melee units en route to an order point hold blind course; ranged units fire back in range.
                let blind_march = !owner_is_hive && hold_course && !is_ranged;

                let target = if returning_home || charging_tp {
                    u.target_id = 0;
                    super::UnitTarget {
                        unit: None,
                        building: None,
                        bypass: None,
                        hold_course: false,
                    }
                } else if blind_march {
                    u.target_id = 0;
                    super::UnitTarget {
                        unit: None,
                        building: None,
                        bypass: None,
                        hold_course: true,
                    }
                } else {
                    Self::find_unit_target_cached(
                        cur_tick,
                        i,
                        u,
                        &ctx,
                        raw_order,
                        hold_course,
                        is_ranged,
                        unit_aggro_r,
                        attack_range,
                        my_r,
                        unit_hit_r,
                    )
                };

                let min_safe_r = if !owner_is_hive && owner_hq_lvl >= 2 {
                    if owner_hq_lvl == 2 {
                        ring1_r
                    } else {
                        ring2_r
                    }
                } else {
                    0.0
                };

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
                    unit_stats.projectile_speed,
                    unit_stats.recoil_unit,
                    unit_stats.bounce_building,
                    raider_fort_mult,
                    raider_gen_mult,
                    min_safe_r,
                    elapsed_sec,
                    ctx.unit_snapshot,
                    &mut new_projectiles,
                    &mut unit_damage_events,
                    &mut building_damage_events,
                );

                let mut move_goal: Option<(f32, f32)> = if target.building.is_none() {
                    target.unit.map(|(_, _, ox, oy)| (ox, oy))
                } else {
                    None
                };

                if target.hold_course
                    || (target.unit.is_none()
                        && target.building.is_none()
                        && u.owner_id != 0
                        && raw_order.is_some())
                {
                    if let Some(ro) = raw_order {
                        let total = squad_totals
                            .get(&(u.owner_id, u.squad))
                            .copied()
                            .unwrap_or(1)
                            .max(1);
                        let base_orbit_r = (48.0 + (total as f32).sqrt() * 8.0).min(80.0);
                        let orbit_r = if total > 8 && (squad_slot & 1) == 1 {
                            base_orbit_r + 24.0
                        } else {
                            base_orbit_r
                        };
                        let ux_rel = u.x - ro.target_x;
                        let uy_rel = u.y - ro.target_y;
                        let r_u = ux_rel.hypot(uy_rel);
                        if r_u > orbit_r + 44.0 {
                            let (dir_x, dir_y) = polar_move_dir(
                                u.x,
                                u.y,
                                ro.target_x,
                                ro.target_y,
                                min_safe_r,
                            );
                            vx = dir_x * speed;
                            vy = dir_y * speed;
                            move_goal = Some((ro.target_x, ro.target_y));
                        } else {
                            let eff_omega = (115.0 / orbit_r).min(1.65);
                            let slot_angle = elapsed_sec * eff_omega
                                + (squad_slot as f32) * (std::f32::consts::TAU / (total as f32));
                            let (rx, ry, theta_u) = if r_u > 1.0 {
                                (ux_rel / r_u, uy_rel / r_u, uy_rel.atan2(ux_rel))
                            } else {
                                (slot_angle.cos(), slot_angle.sin(), slot_angle)
                            };
                            let tx_hat = -ry;
                            let ty_hat = rx;
                            let mut dtheta = (slot_angle - theta_u) % std::f32::consts::TAU;
                            if dtheta > std::f32::consts::PI {
                                dtheta -= std::f32::consts::TAU;
                            } else if dtheta < -std::f32::consts::PI {
                                dtheta += std::f32::consts::TAU;
                            }
                            let v_rad = ((orbit_r - r_u) * 2.2)
                                .clamp(-speed * 0.55, speed * 0.55);
                            let v_tan = (orbit_r * eff_omega
                                + (orbit_r * dtheta * 0.9).clamp(-speed * 0.35, speed * 0.35))
                            .clamp(speed * 0.2, speed * 0.8);
                            vx = rx * v_rad + tx_hat * v_tan;
                            vy = ry * v_rad + ty_hat * v_tan;
                        }
                    }
                } else if target.unit.is_none() && target.building.is_none() && u.owner_id != 0 {
                    if let Some(z) = zones.get(&u.owner_id) {
                        if !charging_tp {
                            if u.squad == 0 {
                                if returning_home {
                                    let (pcx, pcy, _) = base_patrol_circles
                                        .get(&u.owner_id)
                                        .copied()
                                        .unwrap_or((z.x, z.y, z.radius));
                                    let (dir_x, dir_y) =
                                        polar_move_dir(u.x, u.y, pcx, pcy, min_safe_r);
                                    vx = dir_x * speed;
                                    vy = dir_y * speed;
                                    move_goal = Some((pcx, pcy));
                                } else if let Some(alerts) = garrison_alerts.get(&u.owner_id) {
                                    let mut best_alert: Option<(f32, f32, f32)> = None;
                                    for &(ax, ay) in alerts {
                                        let d2 = (ax - u.x) * (ax - u.x) + (ay - u.y) * (ay - u.y);
                                        if best_alert.is_none_or(|(_, _, bd2)| d2 < bd2) {
                                            best_alert = Some((ax, ay, d2));
                                        }
                                    }
                                    if let Some((ax, ay, _)) = best_alert {
                                        let (dir_x, dir_y) =
                                            polar_move_dir(u.x, u.y, ax, ay, min_safe_r);
                                        vx = dir_x * speed;
                                        vy = dir_y * speed;
                                        move_goal = Some((ax, ay));
                                    }
                                } else {
                                    let total =
                                        garrison_counts.get(&u.owner_id).copied().unwrap_or(1).max(1);
                                    let slot_entry =
                                        garrison_slots.entry(u.owner_id).or_insert(0);
                                    let slot = *slot_entry;
                                    *slot_entry += 1;

                                    let (pcx, pcy, p_base_r) = base_patrol_circles
                                        .get(&u.owner_id)
                                        .copied()
                                        .unwrap_or((z.x, z.y, z.radius));
                                    let orbit_r = if total > 14 {
                                        p_base_r + 18.0 + ((slot % 2) as f32) * 18.0
                                    } else {
                                        p_base_r + 20.0
                                    };
                                    let eff_omega = (60.0 / orbit_r.max(95.0)).min(0.45);
                                    let slot_angle = elapsed_sec * eff_omega
                                        + (slot as f32)
                                            * (std::f32::consts::TAU / (total as f32));
                                    let cos_a = slot_angle.cos();
                                    let sin_a = slot_angle.sin();
                                    let mut tx = pcx + orbit_r * cos_a;
                                    let mut ty = pcy + orbit_r * sin_a;
                                    let mut clamped_ring = false;
                                    if min_safe_r > 0.0 {
                                        let safe_r = min_safe_r + 18.0;
                                        let tr = tx.hypot(ty);
                                        if tr < safe_r && tr > 0.001 {
                                            tx = tx / tr * safe_r;
                                            ty = ty / tr * safe_r;
                                            clamped_ring = true;
                                        }
                                    }
                                    // Polar orbital tracking around the base center so drones orbit
                                    // around the perimeter and never chord-cut through the base.
                                    let kp = 2.8;
                                    let (raw_vx, raw_vy) = if clamped_ring {
                                        ((tx - u.x) * kp, (ty - u.y) * kp)
                                    } else {
                                        let ux_rel = u.x - pcx;
                                        let uy_rel = u.y - pcy;
                                        let r_u = ux_rel.hypot(uy_rel);
                                        let (rx, ry, theta_u) = if r_u > 1.0 {
                                            (ux_rel / r_u, uy_rel / r_u, uy_rel.atan2(ux_rel))
                                        } else {
                                            (cos_a, sin_a, slot_angle)
                                        };
                                        let tx_hat = -ry;
                                        let ty_hat = rx;
                                        let mut dtheta = (slot_angle - theta_u) % std::f32::consts::TAU;
                                        if dtheta > std::f32::consts::PI {
                                            dtheta -= std::f32::consts::TAU;
                                        } else if dtheta < -std::f32::consts::PI {
                                            dtheta += std::f32::consts::TAU;
                                        }
                                        let mut v_rad = (orbit_r - r_u) * kp;
                                        if r_u < p_base_r + 6.0 {
                                            // Freshly spawned or displaced inside base: exit outward first
                                            v_rad = v_rad.max(speed * 0.55);
                                        }
                                        let v_tan = orbit_r * eff_omega
                                            + (orbit_r * dtheta * kp)
                                                .clamp(-speed * 0.85, speed * 0.85);
                                        (
                                            rx * v_rad + tx_hat * v_tan,
                                            ry * v_rad + ty_hat * v_tan,
                                        )
                                    };
                                    let raw_len = raw_vx.hypot(raw_vy);
                                    let max_patrol_v = speed * 0.85;
                                    if raw_len > max_patrol_v && raw_len > 0.001 {
                                        vx = (raw_vx / raw_len) * max_patrol_v;
                                        vy = (raw_vy / raw_len) * max_patrol_v;
                                    } else {
                                        vx = raw_vx;
                                        vy = raw_vy;
                                    }
                                }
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
                                        let min_out = speed * 0.55;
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

                if let Some((gx, gy)) = move_goal {
                    if u.owner_id != 0 && (vx * vx + vy * vy) > 1.0 {
                        (vx, vy) = steer_around_buildings(
                            u,
                            &ctx,
                            my_r,
                            owner_is_hive,
                            min_safe_r,
                            vx,
                            vy,
                            gx,
                            gy,
                        );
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
                );

                // Physical circular shield barrier: enemy non-Hive drones bump & bounce off protected bases
                if !shielded_zones.is_empty() && !owner_is_hive {
                    for &(sz_owner, sx, sy, sr) in &shielded_zones {
                        if sz_owner == u.owner_id {
                            continue;
                        }
                        let min_d = sr + my_r + 2.0;
                        let dx = u.x - sx;
                        let dy = u.y - sy;
                        let d2 = dx * dx + dy * dy;
                        if d2 < min_d * min_d {
                            let d = d2.sqrt();
                            let (nx, ny) = if d > 0.001 {
                                (dx / d, dy / d)
                            } else {
                                (1.0, 0.0)
                            };
                            u.x = sx + nx * min_d;
                            u.y = sy + ny * min_d;
                            // Elastic outward bounce + cancel inward velocity so drones visibly impact the barrier
                            let vn = u.vx * nx + u.vy * ny;
                            if vn < 0.0 {
                                u.vx -= nx * vn * 1.4;
                                u.vy -= ny * vn * 1.4;
                            }
                            u.knockback_vx += nx * 165.0;
                            u.knockback_vy += ny * 165.0;
                        }
                    }
                }

                u.knockback_vx *= kb_damp;
                u.knockback_vy *= kb_damp;

                // Keep idle garrison (squad 0) strictly above min_safe_r + 15 px even while base moves along border
                if u.squad == 0 && raw_order.is_none() && min_safe_r > 0.0 {
                    let safe_r = min_safe_r + 15.0;
                    let ur = u.x.hypot(u.y);
                    if ur < safe_r && ur > 0.001 {
                        u.x = u.x / ur * safe_r;
                        u.y = u.y / ur * safe_r;
                    }
                }

                let max_r = if owner_is_hive {
                    (ring1_r - my_r - 4.0).max(0.0)
                } else {
                    (map_r - my_r).max(0.0)
                };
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
