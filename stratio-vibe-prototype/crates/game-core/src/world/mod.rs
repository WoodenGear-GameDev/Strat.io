mod bots;
mod combat;
mod commands;
mod economy;
mod hex;
mod placement;
mod pve;
mod snapshot;
mod spawn;
mod units;

pub use hex::*;

use std::collections::{HashMap, HashSet};
#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;

use rand::rngs::SmallRng;
use rand::SeedableRng;

use crate::config::BalanceConfig;
use crate::events::TickEvents;
use crate::spatial::SpatialGrid;
use crate::telemetry::TelemetryLogger;
use crate::types::{
    Building, CombatHeatSpot, EntityId, EssenceOrb, GameOverEvent, PendingAttractor, PlayerId,
    PlayerState, Projectile, Unit, Zone,
};

#[derive(Debug, Clone)]
pub(super) struct BaseGridCache {
    pub occupied_tris: HashSet<TriCoord>,
    pub free_hexes: Vec<(i32, i32)>,
    pub free_rhombuses: Vec<([TriCoord; 2], (f32, f32))>,
    pub base_center_rel: (f32, f32),
    pub base_radius: f32,
    pub base_avg_radius_from_hq: f32,
}

pub(super) type UnitSnap = (EntityId, PlayerId, f32, f32, u16, u8, f32);
pub(super) type BuildingSnap = Option<(EntityId, PlayerId, f32, f32, f32, u32, u8)>;

pub struct World {
    pub config: BalanceConfig,
    pub tick: u32,
    pub elapsed_sec: f32,
    pub(super) cluster_accum: f32,
    pub(super) last_tlog_snap_sec: f32,
    pub(super) seed: u64,
    pub(super) next_entity_id: EntityId,
    pub(super) next_player_id: PlayerId,
    pub(super) rng: SmallRng,
    pub players: HashMap<PlayerId, PlayerState>,
    pub zones: HashMap<PlayerId, Zone>,
    pub buildings: Vec<Building>,
    pub units: Vec<Unit>,
    pub projectiles: Vec<Projectile>,
    pub essence_orbs: Vec<EssenceOrb>,
    pub telemetry: Option<TelemetryLogger>,
    pub(super) unit_grid: SpatialGrid,
    pub(super) building_grid: SpatialGrid,
    pub(super) building_world_snap: Vec<BuildingSnap>,
    pub(super) unit_world_snap: Vec<UnitSnap>,
    pub(super) base_grid_cache: HashMap<PlayerId, BaseGridCache>,
    pub(super) hive_respawn_accum: f32,
    pub(super) attractor_spawn_accum: f32,
    pub(super) combat_heats: Vec<CombatHeatSpot>,
    pub(super) pending_attractors: Vec<PendingAttractor>,
    pub(super) attractor_activated_at: HashMap<EntityId, f32>,
    pub(super) attractor_damage: HashMap<EntityId, HashMap<PlayerId, u32>>,
    pub(super) hive_hq_damage: HashMap<EntityId, HashMap<PlayerId, u32>>,
    pub sim_fair_respawn: bool,
    pub(super) initial_bots_seeded: bool,
    pub(super) tick_events: TickEvents,
    pub metrics_enabled: bool,
    pub metrics: crate::metrics::SimMetrics,
}

#[derive(Debug, Default, Clone, Copy)]
pub struct StepTimings {
    pub ticks: u64,
    pub bots_ns: u64,
    pub push_repulsion_ns: u64,
    pub eco_spawn_ns: u64,
    pub grid_ns: u64,
    pub turrets_ns: u64,
    pub projectiles_ns: u64,
    pub units_ns: u64,
    pub clustering_ns: u64,
    pub cleanup_ns: u64,
    pub telemetry_ns: u64,
    pub snapshot_ns: u64,
    pub max_tick_ns: u64,
    pub max_tick_num: u32,
    pub max_tick_phases_ns: [u64; 9],
}

impl World {
    pub fn new(mut config: BalanceConfig, seed: u64) -> Self {
        config.rebuild_caches();
        let map_r = config.world.map_radius;
        let attr_init = config.pve.attractor_initial_delay_sec.max(2.0);
        Self {
            config,
            tick: 0,
            elapsed_sec: 0.0,
            cluster_accum: 0.0,
            last_tlog_snap_sec: 0.0,
            seed,
            next_entity_id: 1,
            next_player_id: 1,
            rng: SmallRng::seed_from_u64(seed),
            players: HashMap::new(),
            zones: HashMap::new(),
            buildings: Vec::new(),
            units: Vec::new(),
            projectiles: Vec::new(),
            essence_orbs: Vec::new(),
            telemetry: None,
            unit_grid: SpatialGrid::new_for_world(map_r, 80.0),
            building_grid: SpatialGrid::new_for_world(map_r, 96.0),
            building_world_snap: Vec::with_capacity(2048),
            unit_world_snap: Vec::with_capacity(2048),
            base_grid_cache: HashMap::new(),
            hive_respawn_accum: 0.5,
            attractor_spawn_accum: attr_init,
            combat_heats: Vec::with_capacity(16),
            pending_attractors: Vec::with_capacity(4),
            attractor_activated_at: HashMap::new(),
            attractor_damage: HashMap::new(),
            hive_hq_damage: HashMap::new(),
            sim_fair_respawn: false,
            initial_bots_seeded: false,
            tick_events: TickEvents::default(),
            metrics_enabled: false,
            metrics: crate::metrics::SimMetrics::default(),
        }
    }

    #[inline]
    pub(super) fn invalidate_base_grid(&mut self, player_id: PlayerId) {
        self.base_grid_cache.remove(&player_id);
    }

    #[inline]
    pub fn node_hex_radius(&self) -> i32 {
        self.config.node_hex_radius()
    }

    #[inline]
    pub fn beacon_ext_radius(&self) -> f32 {
        self.config.beacon_ext_radius()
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
        hex::ring_for_radius_with(r, ring1_r, ring2_r)
    }

    #[inline]
    pub(super) fn ring_for_radius(&self, r: f32) -> u8 {
        hex::ring_for_radius_with(r, self.config.world.ring1_radius, self.config.world.ring2_radius)
    }

    #[inline]
    pub fn min_radius_for_hq(&self, hq_lvl: u8, zone_radius: f32) -> f32 {
        hex::min_radius_for_hq_with(hq_lvl, zone_radius, &self.config.world)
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
        zone_radius + self.config.world.base_vision_extra + bonus
    }

    pub(super) fn has_vision_at(&self, player_id: PlayerId, tx: f32, ty: f32) -> bool {
        if let Some(z) = self.zones.get(&player_id) {
            let dx = tx - z.x;
            let dy = ty - z.y;
            let r = self.base_vision_radius(player_id, z.radius);
            if dx * dx + dy * dy <= r * r {
                return true;
            }
            let node_vr = self.beacon_ext_radius() + self.config.world.node_vision_extra;
            let node_vr2 = node_vr * node_vr;
            for b in &self.buildings {
                if b.owner_id == player_id && b.kind == 5 && b.hp > 0 {
                    let bdx = tx - (z.x + b.rel_x);
                    let bdy = ty - (z.y + b.rel_y);
                    if bdx * bdx + bdy * bdy <= node_vr2 {
                        return true;
                    }
                }
            }
        }
        let unit_vr = self.config.world.unit_vision_radius;
        let unit_vr2 = unit_vr * unit_vr;
        for u in &self.units {
            if u.owner_id == player_id && u.hp > 0 {
                let dx = tx - u.x;
                let dy = ty - u.y;
                if dx * dx + dy * dy <= unit_vr2 {
                    return true;
                }
            }
        }
        false
    }

    #[inline]
    pub fn equilibrium_radius(&self, player_id: PlayerId) -> f32 {
        hex::equilibrium_radius_with(self.hq_level_of(player_id), &self.config.world)
    }

    pub(super) fn rebuild_spatial_grids(&mut self) {
        self.unit_grid.clear();
        self.unit_world_snap.clear();
        let r0 = self.config.unit_fast_stats(0).radius;
        let r1 = self.config.unit_fast_stats(1).radius;
        let r2 = self.config.unit_fast_stats(2).radius;
        for (i, u) in self.units.iter().enumerate() {
            let r = match u.kind {
                1 => r1,
                2 => r2,
                _ => r0,
            };
            self.unit_world_snap
                .push((u.id, u.owner_id, u.x, u.y, u.hp, u.kind, r));
            if u.hp > 0 {
                self.unit_grid.insert(i, u.x, u.y);
            }
        }

        self.building_grid.clear();
        self.building_world_snap.clear();
        for (bi, b) in self.buildings.iter().enumerate() {
            if b.hp == 0 {
                self.building_world_snap.push(None);
                continue;
            }
            if b.owner_id == 0 {
                let br = self.config.pve.attractor_radius.max(20.0);
                self.building_world_snap
                    .push(Some((b.id, 0, b.rel_x, b.rel_y, br, b.hp, b.kind)));
                self.building_grid.insert(bi, b.rel_x, b.rel_y);
                continue;
            }
            let Some(z) = self.zones.get(&b.owner_id) else {
                self.building_world_snap.push(None);
                continue;
            };
            let br = self
                .config
                .building_by_kind(b.kind)
                .map(|c| c.radius)
                .unwrap_or(22.0);
            let bx = z.x + b.rel_x;
            let by = z.y + b.rel_y;
            self.building_world_snap
                .push(Some((b.id, b.owner_id, bx, by, br, b.hp, b.kind)));
            self.building_grid.insert(bi, bx, by);
        }
    }

    #[cfg(all(feature = "telemetry-io", not(target_arch = "wasm32")))]
    pub fn enable_telemetry(&mut self, path: impl AsRef<std::path::Path>) -> std::io::Result<()> {
        let mut logger = TelemetryLogger::new(path.as_ref(), self.config.world.tick_rate)?;
        logger.log_meta(
            self.seed,
            self.config.world.tick_rate,
            self.config.world.spawn_protection_sec,
        );
        self.telemetry = Some(logger);
        Ok(())
    }

    pub(super) fn alloc_entity_id(&mut self) -> EntityId {
        let id = self.next_entity_id;
        self.next_entity_id = self.next_entity_id.wrapping_add(1).max(1);
        id
    }

    fn step_ruins(&mut self, dt: f32) {
        let mut expired_owners: Vec<PlayerId> = Vec::new();
        for b in &mut self.buildings {
            if b.hp == 0 && b.ruin_left > 0.0 {
                b.ruin_left = (b.ruin_left - dt).max(0.0);
                if b.ruin_left <= 0.0 {
                    expired_owners.push(b.owner_id);
                }
            }
        }
        if !expired_owners.is_empty() {
            self.buildings.retain(|b| b.hp > 0 || b.ruin_left > 0.0);
            expired_owners.sort_unstable();
            expired_owners.dedup();
            for pid in expired_owners {
                self.invalidate_base_grid(pid);
            }
        }
    }

    fn step_repairs(&mut self, dt: f32) {
        for b in &mut self.buildings {
            if b.repair_left_sec <= 0.0 {
                continue;
            }
            if b.hp == 0 || b.hp >= b.max_hp || b.repair_hp_left == 0 {
                b.repair_left_sec = 0.0;
                b.repair_total_sec = 0.0;
                b.repair_hp_left = 0;
                b.repair_hp_accum = 0.0;
                continue;
            }
            let step = dt.min(b.repair_left_sec);
            let rate = (b.repair_hp_left as f32) / b.repair_left_sec.max(0.001);
            b.repair_left_sec = (b.repair_left_sec - dt).max(0.0);
            if b.repair_left_sec <= 0.0 {
                let add = b.repair_hp_left;
                b.hp = b.hp.saturating_add(add).min(b.max_hp);
                b.repair_total_sec = 0.0;
                b.repair_hp_left = 0;
                b.repair_hp_accum = 0.0;
            } else {
                b.repair_hp_accum += rate * step;
                if b.repair_hp_accum >= 1.0 {
                    let add = (b.repair_hp_accum.floor() as u32).min(b.repair_hp_left);
                    b.repair_hp_accum -= add as f32;
                    b.hp = b.hp.saturating_add(add).min(b.max_hp);
                    b.repair_hp_left = b.repair_hp_left.saturating_sub(add);
                    if b.hp >= b.max_hp || b.repair_hp_left == 0 {
                        b.repair_left_sec = 0.0;
                        b.repair_total_sec = 0.0;
                        b.repair_hp_left = 0;
                        b.repair_hp_accum = 0.0;
                    }
                }
            }
        }
    }

    fn flush_tick_events(&mut self) {
        if !self.tick_events.bot_escape_teleports.is_empty() {
            let mut evs = std::mem::take(&mut self.tick_events.bot_escape_teleports);
            for (pid, is_lv3) in evs.drain(..) {
                if let Some(p) = self.players.get_mut(&pid) {
                    p.escape_tp_deadline = p.survival_sec + 10.0;
                    p.escape_tp_was_lv3 = is_lv3;
                }
            }
            self.tick_events.bot_escape_teleports = evs;
        }
        if !self.tick_events.combat_heats.is_empty() {
            let mut heats = std::mem::take(&mut self.tick_events.combat_heats);
            for (hx, hy, hw) in heats.drain(..) {
                self.record_combat_heat(hx, hy, hw);
            }
            self.tick_events.combat_heats = heats;
        }
        if !self.tick_events.energy_grants.is_empty() {
            let mut grants = std::mem::take(&mut self.tick_events.energy_grants);
            for (pid, amount, cap_mult) in grants.drain(..) {
                self.grant_energy(pid, amount, cap_mult);
            }
            self.tick_events.energy_grants = grants;
        }
        if !self.tick_events.essence_drops.is_empty() {
            let mut drops = std::mem::take(&mut self.tick_events.essence_drops);
            for (x, y, amount, spread) in drops.drain(..) {
                self.spawn_essence_drops(x, y, amount, spread);
            }
            self.tick_events.essence_drops = drops;
        }
    }

    pub fn step(&mut self, dt: f32) -> Vec<GameOverEvent> {
        self.tick = self.tick.wrapping_add(1);
        self.elapsed_sec += dt;
        self.tick_events.clear();
        for player in self.players.values_mut() {
            player.survival_sec += dt;
            if player.spawn_protection_left > 0.0 {
                player.spawn_protection_left = (player.spawn_protection_left - dt).max(0.0);
            }
        }
        self.step_ruins(dt);
        self.step_repairs(dt);

        self.step_bots(dt);
        self.flush_tick_events();
        self.step_pve(dt);
        self.step_engine_movement(dt);
        self.step_mass_gravity(dt);
        self.step_zone_repulsion(dt);
        self.step_income_and_spawning(dt);
        self.rebuild_spatial_grids();
        self.step_turrets(dt);
        self.step_projectiles(dt);
        self.step_units(dt);
        self.step_essence_orbs(dt);
        self.step_teleport(dt);
        self.cluster_accum += dt;
        if self.cluster_accum >= 0.5 {
            self.cluster_accum %= 0.5;
            self.step_squad_clustering();
        }
        let game_overs = self.step_cleanup();
        self.flush_tick_events();
        if self.metrics_enabled {
            self.record_sim_metrics_tick(dt);
        }
        self.record_telemetry_tick();
        game_overs
    }

    fn record_sim_metrics_tick(&mut self, dt: f32) {
        self.metrics.ticks += 1;
        self.metrics.total_sec += f64::from(dt);

        // Track top-3 leaderboard ticks & survival/combat ticks per profile
        let mut ranked: Vec<(PlayerId, u32, usize)> = Vec::with_capacity(self.players.len());
        let mut lv3_bases: u64 = 0;
        for p in self.players.values_mut() {
            if !p.is_bot || p.is_hive {
                continue;
            }
            let idx = usize::from(p.bot_archetype).min(crate::metrics::NUM_BOT_PROFILES - 1);
            self.metrics.profile_alive_ticks[idx] += 1;
            if p.hq_level >= 3 {
                lv3_bases += 1;
            }
            if p.is_in_combat() {
                self.metrics.profile_combat_ticks[idx] += 1;
            }
            if p.repair_save_deadline > 0.0 && p.survival_sec >= p.repair_save_deadline {
                p.repair_save_deadline = 0.0;
                self.metrics.repair_saves += 1;
            }
            if p.escape_tp_deadline > 0.0 && p.survival_sec >= p.escape_tp_deadline {
                p.escape_tp_deadline = 0.0;
                self.metrics.tp_escape_survived += 1;
                if p.escape_tp_was_lv3 {
                    self.metrics.tp_escape_lv3_survived += 1;
                }
                p.escape_tp_was_lv3 = false;
            }
            ranked.push((p.id, p.score, idx));
        }
        ranked.sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        for &(_, score, idx) in ranked.iter().take(3) {
            if score > 0 {
                self.metrics.profile_top3_ticks[idx] += 1;
            }
        }

        // Track live Lv3 bases & their Nodes, plus alive PvP drones per ring
        self.metrics.lv3_base_ticks += lv3_bases;
        if lv3_bases > 0 {
            let mut lv3_nodes: u64 = 0;
            for b in &self.buildings {
                if b.kind == 5
                    && b.hp > 0
                    && self
                        .players
                        .get(&b.owner_id)
                        .is_some_and(|p| p.is_bot && !p.is_hive && p.hq_level >= 3)
                {
                    lv3_nodes += 1;
                }
            }
            self.metrics.lv3_nodes_sum_ticks += lv3_nodes;
        }
        let ring1_r = self.config.world.ring1_radius;
        let ring2_r = self.config.world.ring2_radius;
        for u in &self.units {
            if u.hp == 0 {
                continue;
            }
            if self
                .players
                .get(&u.owner_id)
                .is_some_and(|p| !p.is_hive)
            {
                let r_idx =
                    usize::from(Self::ring_for_radius_with(u.x.hypot(u.y), ring1_r, ring2_r))
                        .saturating_sub(1)
                        .min(2);
                self.metrics.drones_alive_ring_ticks[r_idx] += 1;
            }
        }

        // Track per-profile live Engine count, base speed, and full Lv3 build breakdown
        // [0]=turrets, [1]=factories, [2]=generators, [3]=engines, [4]=nodes
        let mut b_counts_by_owner: std::collections::HashMap<PlayerId, [u64; 5]> =
            std::collections::HashMap::new();
        for b in &self.buildings {
            if b.hp == 0 || b.owner_id == 0 {
                continue;
            }
            let slot = match b.kind {
                2 => {
                    if b.level >= 2 {
                        let m = usize::from(b.meta & 0x03).min(2);
                        self.metrics.turret_mode_ticks[m] += 1;
                    }
                    0
                }
                3 => 1,
                1 => 2,
                6 => 3,
                5 => 4,
                _ => continue,
            };
            b_counts_by_owner.entry(b.owner_id).or_insert([0; 5])[slot] += 1;
        }
        let speed_samples: Vec<(usize, u8, [u64; 5], f64)> = self
            .players
            .values()
            .filter(|p| p.is_bot && !p.is_hive)
            .map(|p| {
                let idx = usize::from(p.bot_archetype).min(crate::metrics::NUM_BOT_PROFILES - 1);
                let bc = b_counts_by_owner.get(&p.id).copied().unwrap_or([0; 5]);
                let spd = if bc[3] > 0 {
                    f64::from(self.base_speed_of(p.id))
                } else {
                    0.0
                };
                (idx, p.hq_level, bc, spd)
            })
            .collect();
        for (idx, hq_lvl, bc, spd) in speed_samples {
            self.metrics.profile_engines_ticks[idx] += bc[3];
            self.metrics.profile_base_speed_sum_ticks[idx] += spd;
            if hq_lvl >= 3 {
                self.metrics.profile_lv3_alive_ticks[idx] += 1;
                self.metrics.profile_lv3_turrets_ticks[idx] += bc[0];
                self.metrics.profile_lv3_factories_ticks[idx] += bc[1];
                self.metrics.profile_lv3_generators_ticks[idx] += bc[2];
                self.metrics.profile_lv3_engines_ticks[idx] += bc[3];
                self.metrics.profile_lv3_nodes_ticks[idx] += bc[4];
                self.metrics.profile_lv3_speed_sum_ticks[idx] += spd;
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn step_profiled(&mut self, dt: f32, timings: &mut StepTimings) -> Vec<GameOverEvent> {
        let t_start = Instant::now();
        self.tick = self.tick.wrapping_add(1);
        self.elapsed_sec += dt;
        self.tick_events.clear();
        for player in self.players.values_mut() {
            player.survival_sec += dt;
            if player.spawn_protection_left > 0.0 {
                player.spawn_protection_left = (player.spawn_protection_left - dt).max(0.0);
            }
        }
        self.step_ruins(dt);
        self.step_repairs(dt);

        let t0 = Instant::now();
        self.step_bots(dt);
        self.flush_tick_events();
        self.step_pve(dt);
        let t1 = Instant::now();
        self.step_engine_movement(dt);
        self.step_mass_gravity(dt);
        self.step_zone_repulsion(dt);
        let t2 = Instant::now();
        self.step_income_and_spawning(dt);
        let t3 = Instant::now();
        self.rebuild_spatial_grids();
        let t3b = Instant::now();
        self.step_turrets(dt);
        let t4 = Instant::now();
        self.step_projectiles(dt);
        let t5 = Instant::now();
        self.step_units(dt);
        self.step_essence_orbs(dt);
        self.step_teleport(dt);
        let t6 = Instant::now();
        self.cluster_accum += dt;
        if self.cluster_accum >= 0.5 {
            self.cluster_accum %= 0.5;
            self.step_squad_clustering();
        }
        let t7 = Instant::now();
        let game_overs = self.step_cleanup();
        self.flush_tick_events();
        let t8 = Instant::now();
        self.record_telemetry_tick();
        let t9 = Instant::now();

        let b_ns = (t1 - t0).as_nanos() as u64;
        let p_ns = (t2 - t1).as_nanos() as u64;
        let e_ns = (t3 - t2).as_nanos() as u64;
        let g_ns = (t3b - t3).as_nanos() as u64;
        let tu_ns = (t4 - t3b).as_nanos() as u64;
        let pr_ns = (t5 - t4).as_nanos() as u64;
        let u_ns = (t6 - t5).as_nanos() as u64;
        let cl_ns = (t7 - t6).as_nanos() as u64;
        let cu_ns = (t8 - t7).as_nanos() as u64;
        let tl_ns = (t9 - t8).as_nanos() as u64;

        timings.ticks += 1;
        timings.bots_ns += b_ns;
        timings.push_repulsion_ns += p_ns;
        timings.eco_spawn_ns += e_ns;
        timings.grid_ns += g_ns;
        timings.turrets_ns += tu_ns;
        timings.projectiles_ns += pr_ns;
        timings.units_ns += u_ns;
        timings.clustering_ns += cl_ns;
        timings.cleanup_ns += cu_ns;
        timings.telemetry_ns += tl_ns;
        let total = (t9 - t_start).as_nanos() as u64;
        if total > timings.max_tick_ns {
            timings.max_tick_ns = total;
            timings.max_tick_num = self.tick;
            timings.max_tick_phases_ns =
                [b_ns, p_ns, e_ns, g_ns, tu_ns, pr_ns, u_ns, cl_ns, cu_ns];
        }
        game_overs
    }
}
