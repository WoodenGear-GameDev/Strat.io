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
use std::time::Instant;

use rand::rngs::SmallRng;
use rand::SeedableRng;

use crate::config::BalanceConfig;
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
    pub sim_fair_respawn: bool,
    pub(super) initial_bots_seeded: bool,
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
            sim_fair_respawn: false,
            initial_bots_seeded: false,
            metrics_enabled: false,
            metrics: crate::metrics::SimMetrics::default(),
        }
    }

    #[inline]
    pub(super) fn invalidate_base_grid(&mut self, player_id: PlayerId) {
        self.base_grid_cache.remove(&player_id);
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

    pub fn step(&mut self, dt: f32) -> Vec<GameOverEvent> {
        self.tick = self.tick.wrapping_add(1);
        self.elapsed_sec += dt;
        for player in self.players.values_mut() {
            player.survival_sec += dt;
            if player.spawn_protection_left > 0.0 {
                player.spawn_protection_left = (player.spawn_protection_left - dt).max(0.0);
            }
        }
        self.step_ruins(dt);
        self.step_repairs(dt);

        self.step_bots(dt);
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
                2 => 0,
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

    pub fn step_profiled(&mut self, dt: f32, timings: &mut StepTimings) -> Vec<GameOverEvent> {
        let t_start = Instant::now();
        self.tick = self.tick.wrapping_add(1);
        self.elapsed_sec += dt;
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

#[cfg(test)]
mod iter13_tests {
    use super::World;
    use crate::config::BalanceConfig;
    use crate::protocol::ClientMessage;
    use crate::telemetry::{SRC_TURRET_3, SRC_UNKNOWN};
    use crate::types::{Building, EssenceOrb, PendingAttractor, Unit};

    fn test_world() -> World {
        let raw = include_str!("../../../../config/balance.json");
        let mut cfg = BalanceConfig::from_json(raw).expect("valid balance.json");
        cfg.world.bot_count = 0;
        cfg.pve.hive_count = 0;
        cfg.pve.attractor_max_active = 0;
        World::new(cfg, 12345)
    }

    #[test]
    fn essence_deflation_formulas_match_spec() {
        let mut w = test_world();
        let killer = w.add_player("Killer".into(), None, 0, 0);
        let victim = w.add_player("Victim".into(), None, 0, 0);
        // Place victim in Ring 3 (r = 3800) so ring_bonus = 1.2
        w.zones.get_mut(&victim).unwrap().x = 3800.0;
        w.zones.get_mut(&victim).unwrap().y = 0.0;
        w.players.get_mut(&killer).unwrap().trophies = 0.0;

        // 1. Drone kill in R3 drops 0 Essence (Essence only comes from buildings, HQs, Beacons, Hive HQs)
        for src in [0_u8, SRC_TURRET_3] {
            w.players.get_mut(&killer).unwrap().trophies = 0.0;
            w.essence_orbs.clear();
            let uid = w.alloc_entity_id();
            w.units.push(Unit {
                id: uid,
                owner_id: victim,
                kind: 2,
                squad: 0,
                x: 3800.0,
                y: 0.0,
                vx: 0.0,
                vy: 0.0,
                hp: 0,
                max_hp: 860,
                attack_cooldown_left: 0.0,
                last_hit_by: Some(killer),
                last_hit_src: src,
                regen_accum: 0.0,
                home_id: 0,
                knockback_vx: 0.0,
                knockback_vy: 0.0,
                target_id: 0,
                target_idx: 0,
                target_is_building: false,
                is_reinforce: false,
            });
            let _ = w.step_cleanup();
            assert_eq!(w.players[&killer].trophies, 0.0);
            assert!(w.essence_orbs.is_empty(), "drone kills must drop 0 Essence");
        }

        // 2. Factory Lv3 (invested_cost = 750) in R3 -> drops round(750 * 0.04 * 1.2) = 36
        w.players.get_mut(&killer).unwrap().trophies = 0.0;
        w.essence_orbs.clear();
        let fab_id = w.alloc_entity_id();
        let (rx, ry) = super::hex::hex_to_rel(1, 0);
        w.buildings.push(Building {
            id: fab_id,
            owner_id: victim,
            kind: 3,
            level: 3,
            meta: 0,
            rel_x: rx,
            rel_y: ry,
            hp: 0,
            max_hp: 680,
            angle: 0,
            cooldown_left: 0.0,
            invested_cost: 750.0,
            invested_trophies: 0.0,
            last_hit_by: Some(killer),
            last_hit_src: 0,
            ruin_left: 0.0,
            repair_left_sec: 0.0,
            repair_total_sec: 0.0,
            repair_hp_left: 0,
            repair_hp_accum: 0.0,
        });
        let _ = w.step_cleanup();
        assert_eq!(w.players[&killer].trophies, 0.0);
        assert_eq!(w.essence_orbs.iter().map(|o| o.amount).sum::<f32>(), 36.0);

        // 3. Engine Lv3 (410 E + 220 T) in R3 -> drops round((410*0.04 + 220*0.20)*1.2) = 72
        w.players.get_mut(&killer).unwrap().trophies = 0.0;
        w.essence_orbs.clear();
        let eng_id = w.alloc_entity_id();
        let (rx2, ry2) = super::hex::hex_to_rel(-1, 0);
        w.buildings.push(Building {
            id: eng_id,
            owner_id: victim,
            kind: 6,
            level: 3,
            meta: 0,
            rel_x: rx2,
            rel_y: ry2,
            hp: 0,
            max_hp: 600,
            angle: 0,
            cooldown_left: 0.0,
            invested_cost: 410.0,
            invested_trophies: 220.0,
            last_hit_by: Some(killer),
            last_hit_src: 0,
            ruin_left: 0.0,
            repair_left_sec: 0.0,
            repair_total_sec: 0.0,
            repair_hp_left: 0,
            repair_hp_accum: 0.0,
        });
        let _ = w.step_cleanup();
        assert_eq!(w.players[&killer].trophies, 0.0);
        assert_eq!(w.essence_orbs.iter().map(|o| o.amount).sum::<f32>(), 72.0);

        // 4. BFS cascade detachment drops 50% reward (detached Factory Lv3 in R3 -> 18 instead of 36)
        w.players.get_mut(&killer).unwrap().trophies = 0.0;
        w.essence_orbs.clear();
        w.players.get_mut(&victim).unwrap().hq_level = 3;
        let (n_rx, n_ry) = super::hex::hex_to_rel(2, 0);
        let node_id = w.alloc_entity_id();
        w.buildings.push(Building {
            id: node_id,
            owner_id: victim,
            kind: 5,
            level: 1,
            meta: 0,
            rel_x: n_rx,
            rel_y: n_ry,
            hp: 0,
            max_hp: 900,
            angle: 0,
            cooldown_left: 0.0,
            invested_cost: 0.0,
            invested_trophies: 0.0,
            last_hit_by: Some(killer),
            last_hit_src: 0,
            ruin_left: 0.0,
            repair_left_sec: 0.0,
            repair_total_sec: 0.0,
            repair_hp_left: 0,
            repair_hp_accum: 0.0,
        });
        // Place a Factory Lv3 at (3,0), which is supported ONLY by the dead Node at (2,0)
        let (f_rx, f_ry) = super::hex::hex_to_rel(3, 0);
        let det_fab_id = w.alloc_entity_id();
        w.buildings.push(Building {
            id: det_fab_id,
            owner_id: victim,
            kind: 3,
            level: 3,
            meta: 0,
            rel_x: f_rx,
            rel_y: f_ry,
            hp: 680,
            max_hp: 680,
            angle: 0,
            cooldown_left: 0.0,
            invested_cost: 750.0,
            invested_trophies: 0.0,
            last_hit_by: None,
            last_hit_src: SRC_UNKNOWN,
            ruin_left: 0.0,
            repair_left_sec: 0.0,
            repair_total_sec: 0.0,
            repair_hp_left: 0,
            repair_hp_accum: 0.0,
        });
        let _ = w.step_cleanup();
        // Node had 0 invested -> 0; detached Factory Lv3 in R3 -> round(750 * 0.04 * 1.2 * 0.5) = 18
        assert_eq!(w.players[&killer].trophies, 0.0);
        assert_eq!(w.essence_orbs.iter().map(|o| o.amount).sum::<f32>(), 18.0);

        // 5. HQ Lv3 kill in R3 with victim_trophies = 200 -> drops round((350 + 200*0.25)*1.2) = 480
        //    scattered across the base's average radius from HQ
        let expected_hq_r = w.base_avg_radius_from_hq(victim);
        assert!(expected_hq_r > 130.0 && expected_hq_r < 160.0, "Lv3 avg radius from HQ={expected_hq_r}");
        w.players.get_mut(&killer).unwrap().trophies = 0.0;
        w.essence_orbs.clear();
        w.players.get_mut(&victim).unwrap().trophies = 200.0;
        let hq = w
            .buildings
            .iter_mut()
            .find(|b| b.owner_id == victim && b.kind == 0)
            .unwrap();
        hq.hp = 0;
        hq.last_hit_by = Some(killer);
        hq.last_hit_src = 0;
        let _ = w.step_cleanup();
        assert_eq!(w.players[&killer].trophies, 0.0);
        assert_eq!(w.essence_orbs.iter().map(|o| o.amount).sum::<f32>(), 480.0);
        assert!(w.essence_orbs.len() >= 20, "HQ loot should burst into many orbs");
        for _ in 0..28 {
            w.step_essence_orbs(0.05);
        }
        let max_hq_scatter = w
            .essence_orbs
            .iter()
            .map(|o| (o.x - 3800.0).hypot(o.y))
            .fold(0.0_f32, f32::max);
        assert!(
            max_hq_scatter >= expected_hq_r * 0.78 && max_hq_scatter <= expected_hq_r * 1.15,
            "expected HQ scatter ~{expected_hq_r}, got {max_hq_scatter}"
        );
    }

    #[test]
    fn beacon_telegraph_per_ring_pools_and_raider_modifiers() {
        let mut w = test_world();
        w.config.pve.attractor_max_active = 1;
        w.config.pve.attractor_initial_delay_sec = 0.1;
        w.config.pve.attractor_telegraph_sec = 20.0;
        w.attractor_spawn_accum = 0.05;

        let p1 = w.add_player("P1".into(), None, 0, 0);
        let p2 = w.add_player("P2".into(), None, 0, 0);
        for pid in [p1, p2] {
            w.players.get_mut(&pid).unwrap().spawn_protection_left = 0.0;
            w.players.get_mut(&pid).unwrap().trophies = 0.0;
            w.players.get_mut(&pid).unwrap().energy = 0.0;
        }

        // Tick 0.1s -> telegraph must appear, active building must NOT exist yet
        let _ = w.step(0.1);
        assert_eq!(w.pending_attractors.len(), 1);
        assert!(w.buildings.iter().all(|b| b.owner_id != 0));
        // Snapshot must expose telegraph through fog of war (hp = 0)
        let meta = w.compute_snapshot_shared_meta();
        let snap_bytes = w.encode_snapshot_for_player(p1, &meta).unwrap();
        assert!(!snap_bytes.is_empty());

        // Advance 20.0s -> Beacon must activate with exact ring HP
        for _ in 0..200 {
            let _ = w.step(0.1);
        }
        assert!(w.pending_attractors.is_empty());
        let attr = w
            .buildings
            .iter()
            .find(|b| b.owner_id == 0 && b.kind == 6)
            .expect("active beacon materialized");
        let ring = w.ring_for_radius(attr.rel_x.hypot(attr.rel_y));
        assert_eq!(
            attr.max_hp,
            w.config.pve.attractor_hp_by_ring[usize::from(ring - 1)]
        );

        // Verify Ring 3 Beacon has 5x HP (100_000) & drops ALL 5x Essence (2500) onto the ground!
        assert_eq!(w.config.pve.attractor_hp_by_ring, [27500, 55000, 100000]);
        assert_eq!(w.config.pve.attractor_trophy_by_ring, [800.0, 1600.0, 2500.0]);
        w.essence_orbs.clear();
        let r3_id = w.alloc_entity_id();
        w.materialize_attractor(PendingAttractor {
            id: r3_id,
            x: 3800.0,
            y: 0.0,
            ring: 3,
            max_hp: 100_000,
            radius: 36.0,
            remaining_sec: 0.0,
            total_sec: 20.0,
        });
        w.attractor_damage.insert(
            r3_id,
            [(p1, 80_000_u32), (p2, 20_000_u32)].into_iter().collect(),
        );
        {
            let b = w.buildings.iter_mut().find(|b| b.id == r3_id).unwrap();
            b.hp = 0;
            b.last_hit_by = Some(p2);
        }
        let _ = w.step_cleanup();
        // Score & Energy go to participants, while ALL 2500 Essence drops as Slither.io orbs
        assert_eq!(w.players[&p1].trophies, 0.0);
        assert_eq!(w.players[&p2].trophies, 0.0);
        assert_eq!(w.players[&p1].score, 450); // round(0.75 * 0.80 * 750) = 450
        assert_eq!(w.players[&p2].score, 301); // round(112.5) + round(187.5) = 113 + 188
        let dropped_beacon_t: f32 = w.essence_orbs.iter().map(|o| o.amount).sum();
        assert!((dropped_beacon_t - 2500.0).abs() < 0.01, "expected 2500 dropped, got {dropped_beacon_t}");
        assert!(w.essence_orbs.len() >= 45, "5x Beacon should burst into a lush orb shower");
        // Advance 1.4s so Beacon orbs settle and verify scatter spans up to ~9x Beacon radius (324px)
        for _ in 0..28 {
            w.step_essence_orbs(0.05);
        }
        let max_scatter = w
            .essence_orbs
            .iter()
            .map(|o| (o.x - 3800.0).hypot(o.y))
            .fold(0.0_f32, f32::max);
        let expected_r = w.config.pve.attractor_radius * 9.0;
        assert!(
            max_scatter >= expected_r * 0.80 && max_scatter <= expected_r * 1.15,
            "expected Beacon scatter radius ~{expected_r} (9x beacon), got max_scatter={max_scatter}"
        );

        // Verify Raider damage modifiers: -45% vs Beacon (11), +15% vs Generator (23), 100% vs Engine (20)
        let raider_base = w.config.unit_fast_stats(0).damage;
        assert_eq!(raider_base, 20.0);
        let gen_id = w.alloc_entity_id();
        let eng_id = w.alloc_entity_id();
        let bcn_id = w.alloc_entity_id();
        w.zones.get_mut(&p2).unwrap().x = 1000.0;
        w.zones.get_mut(&p2).unwrap().y = 0.0;
        w.buildings.push(Building {
            id: gen_id,
            owner_id: p2,
            kind: 1,
            level: 3,
            meta: 0,
            rel_x: 0.0,
            rel_y: 40.0,
            hp: 300,
            max_hp: 300,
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
        });
        w.buildings.push(Building {
            id: eng_id,
            owner_id: p2,
            kind: 6,
            level: 3,
            meta: 0,
            rel_x: 0.0,
            rel_y: -40.0,
            hp: 600,
            max_hp: 600,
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
        });
        w.materialize_attractor(PendingAttractor {
            id: bcn_id,
            x: 2500.0,
            y: 0.0,
            ring: 2,
            max_hp: 11000,
            radius: 36.0,
            remaining_sec: 0.0,
            total_sec: 20.0,
        });
        // Spawn 3 Raiders adjacent to Generator, Engine, and Beacon (use multi-squad bot flag for simultaneous 3-target check)
        w.players.get_mut(&p1).unwrap().is_bot = true;
        for (sq, ux, uy, target_bid, tx, ty) in [
            (1_u8, 1000.0, 62.0, gen_id, 1000.0, 40.0),
            (2_u8, 1000.0, -70.0, eng_id, 1000.0, -40.0),
            (3_u8, 2500.0, 44.0, bcn_id, 2500.0, 0.0),
        ] {
            let uid = w.alloc_entity_id();
            w.units.push(Unit {
                id: uid,
                owner_id: p1,
                kind: 0,
                squad: sq,
                x: ux,
                y: uy,
                vx: 0.0,
                vy: 0.0,
                hp: 125,
                max_hp: 125,
                attack_cooldown_left: 0.0,
                last_hit_by: None,
                last_hit_src: SRC_UNKNOWN,
                regen_accum: 0.0,
                home_id: 0,
                knockback_vx: 0.0,
                knockback_vy: 0.0,
                target_id: 0,
                target_idx: 0,
                target_is_building: false,
                is_reinforce: false,
            });
            let _ = w.apply_command(
                p1,
                ClientMessage::SetSquadTarget {
                    squad: sq,
                    target_x: tx,
                    target_y: ty,
                    focus_building_id: target_bid,
                },
            );
        }
        let _ = w.step(0.05);
        let gen_dmg = 300 - w.buildings.iter().find(|b| b.id == gen_id).unwrap().hp;
        let eng_dmg = 600 - w.buildings.iter().find(|b| b.id == eng_id).unwrap().hp;
        let bcn_dmg = 11000 - w.buildings.iter().find(|b| b.id == bcn_id).unwrap().hp;
        assert_eq!(gen_dmg, 23, "Raider vs Generator should be +15% (23)");
        assert_eq!(eng_dmg, 20, "Raider vs Engine should be 100% (20)");
        assert_eq!(bcn_dmg, 11, "Raider vs Beacon should be -45% (11)");
    }

    #[test]
    fn hives_spawn_in_ring1_and_teleport_blocks_lower_rings() {
        let mut w = test_world();
        w.config.pve.hive_count = 3;
        w.hive_respawn_accum = 0.0;
        for _ in 0..40 {
            let _ = w.step(0.1);
        }
        let hives: Vec<_> = w
            .players
            .values()
            .filter(|p| p.is_hive)
            .map(|p| p.id)
            .collect();
        assert_eq!(hives.len(), 3);
        for hid in hives {
            let z = &w.zones[&hid];
            let r = z.x.hypot(z.y);
            assert_eq!(
                w.ring_for_radius(r),
                1,
                "Hive must spawn in Ring 1, got r={r}"
            );
        }

        // Verify Lv3 player cannot teleport into Ring 1 or Ring 2 (r < ring2_r + zone_r + 60)
        let p = w.add_player("Lv3".into(), None, 0, 0);
        w.players.get_mut(&p).unwrap().hq_level = 3;
        w.players.get_mut(&p).unwrap().energy = 2000.0;
        w.zones.get_mut(&p).unwrap().x = 3600.0;
        w.zones.get_mut(&p).unwrap().y = 0.0;
        w.zones.get_mut(&p).unwrap().radius = 145.0;
        // Put a scout unit in Ring 1 so vision isn't the rejection reason
        let uid = w.alloc_entity_id();
        w.units.push(Unit {
            id: uid,
            owner_id: p,
            kind: 0,
            squad: 1,
            x: 1000.0,
            y: 0.0,
            vx: 0.0,
            vy: 0.0,
            hp: 125,
            max_hp: 125,
            attack_cooldown_left: 0.0,
            last_hit_by: None,
            last_hit_src: SRC_UNKNOWN,
            regen_accum: 0.0,
            home_id: 0,
            knockback_vx: 0.0,
            knockback_vy: 0.0,
            target_id: 0,
            target_idx: 0,
            target_is_building: false,
            is_reinforce: false,
        });
        let err = w.apply_command(
            p,
            ClientMessage::TeleportZone {
                target_x: 1000.0,
                target_y: 0.0,
            },
        );
        assert_eq!(err, Some(12), "Lv3 teleport into Ring 1 must be rejected");
        let err2 = w.apply_command(
            p,
            ClientMessage::TeleportZone {
                target_x: 3450.0, // < 3300 + 145 + 60 = 3505
                target_y: 0.0,
            },
        );
        assert_eq!(
            err2,
            Some(12),
            "Lv3 teleport below ring2 + zone_r + 60 must be rejected"
        );
    }

    #[test]
    fn repair_timer_scales_with_lost_hp_and_heals_over_time() {
        let mut w = test_world();
        let p = w.add_player("Builder".into(), None, 0, 0);
        w.players.get_mut(&p).unwrap().energy = 10_000.0;

        let b_light = w.alloc_entity_id();
        let b_heavy = w.alloc_entity_id();
        let b_doomed = w.alloc_entity_id();
        for (id, rel_x, hp, max_hp) in [
            (b_light, 40.0_f32, 300_u32, 400_u32),  // 25% lost -> 2.5s
            (b_heavy, -40.0_f32, 100_u32, 400_u32), // 75% lost -> 7.5s
            (b_doomed, 0.0_f32, 200_u32, 400_u32),  // 50% lost -> 5.0s
        ] {
            w.buildings.push(Building {
                id,
                owner_id: p,
                kind: 2,
                level: 1,
                meta: 0,
                rel_x,
                rel_y: 40.0,
                hp,
                max_hp,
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
            });
        }

        // Start repairs on light & heavy damage buildings
        assert_eq!(
            w.apply_command(p, ClientMessage::RepairBuilding { building_id: b_light }),
            None
        );
        assert_eq!(
            w.apply_command(p, ClientMessage::RepairBuilding { building_id: b_heavy }),
            None
        );
        // Duplicate repair while active must fail with code 19 and not double-charge
        let energy_after_start = w.players[&p].energy;
        assert_eq!(
            w.apply_command(p, ClientMessage::RepairBuilding { building_id: b_light }),
            Some(19)
        );
        assert!((w.players[&p].energy - energy_after_start).abs() < 1e-3);

        let light_dur = w
            .buildings
            .iter()
            .find(|b| b.id == b_light)
            .unwrap()
            .repair_total_sec;
        let heavy_dur = w
            .buildings
            .iter()
            .find(|b| b.id == b_heavy)
            .unwrap()
            .repair_total_sec;
        assert!((light_dur - 2.5).abs() < 0.05, "25% lost -> ~2.5s, got {light_dur}");
        assert!((heavy_dur - 7.5).abs() < 0.05, "75% lost -> ~7.5s, got {heavy_dur}");
        assert!(heavy_dur > light_dur * 2.5);

        // Not instantly healed on tick 0
        assert_eq!(w.buildings.iter().find(|b| b.id == b_light).unwrap().hp, 300);

        // Snapshot during repair must encode non-zero repair_ds & repair_total_ds (26 bytes/building)
        let meta = w.compute_snapshot_shared_meta();
        let bytes = w.encode_snapshot_for_player(p, &meta).expect("snapshot bytes");
        let mut pos = crate::protocol::SNAPSHOT_HEADER_BYTES;
        let zone_count = u16::from_le_bytes([bytes[pos], bytes[pos + 1]]) as usize;
        pos += 2 + zone_count * crate::protocol::SNAPSHOT_ZONE_BYTES;
        let b_count = u16::from_le_bytes([bytes[pos], bytes[pos + 1]]) as usize;
        pos += 2;
        let mut found_light = None;
        for _ in 0..b_count {
            let bid = u32::from_le_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]]);
            let repair_ds = bytes[pos + 24];
            let repair_total_ds = bytes[pos + 25];
            if bid == b_light {
                found_light = Some((repair_ds, repair_total_ds));
            }
            pos += crate::protocol::SNAPSHOT_BUILDING_BYTES;
        }
        assert_eq!(found_light, Some((25, 25)));

        // Step 1.25s (half of b_light): partially healed, still repairing
        for _ in 0..25 {
            let _ = w.step(0.05);
        }
        let light_mid = w.buildings.iter().find(|b| b.id == b_light).unwrap();
        assert!(
            light_mid.hp > 330 && light_mid.hp < 370,
            "expected ~350 HP midway, got {}",
            light_mid.hp
        );
        assert!(light_mid.repair_left_sec > 1.0);

        // Step another 1.5s (2.75s total): b_light finished at full HP, b_heavy still repairing
        for _ in 0..30 {
            let _ = w.step(0.05);
        }
        let light_done = w.buildings.iter().find(|b| b.id == b_light).unwrap();
        assert_eq!(light_done.hp, 400);
        assert_eq!(light_done.repair_left_sec, 0.0);
        let heavy_mid = w.buildings.iter().find(|b| b.id == b_heavy).unwrap();
        assert!(heavy_mid.hp > 150 && heavy_mid.hp < 380);
        assert!(heavy_mid.repair_left_sec > 4.0);

        // Step another 5.0s (7.75s total): b_heavy finishes at full HP
        for _ in 0..100 {
            let _ = w.step(0.05);
        }
        let heavy_done = w.buildings.iter().find(|b| b.id == b_heavy).unwrap();
        assert_eq!(heavy_done.hp, 400);
        assert_eq!(heavy_done.repair_left_sec, 0.0);

        // Destroyed building mid-repair must clear timer and NOT revive
        assert_eq!(
            w.apply_command(p, ClientMessage::RepairBuilding { building_id: b_doomed }),
            None
        );
        w.buildings.iter_mut().find(|b| b.id == b_doomed).unwrap().hp = 0;
        let _ = w.step(0.05);
        if let Some(doomed) = w.buildings.iter().find(|b| b.id == b_doomed) {
            assert_eq!(doomed.hp, 0);
            assert_eq!(doomed.repair_left_sec, 0.0);
        }
    }

    #[test]
    fn base_patrol_circle_tracks_expanded_base_and_max_level_returns_code_6() {
        let mut w = test_world();
        let p = w.add_player("Expander".into(), None, 0, 0);
        w.players.get_mut(&p).unwrap().energy = 20_000.0;
        w.players.get_mut(&p).unwrap().trophies = 5_000.0;
        w.zones.get_mut(&p).unwrap().x = 3800.0;
        w.zones.get_mut(&p).unwrap().y = 0.0;

        // Lv1 base: centered at zone origin, radius >= 95
        let (cx1, cy1, r1) = w.base_bounding_circle(p).unwrap();
        assert!((cx1 - 3800.0).abs() < 0.5 && cy1.abs() < 0.5);
        assert!(r1 >= 95.0 && r1 < 105.0, "unexpected Lv1 r={r1}");

        // Upgrade HQ to Lv3
        let hq_id = w.buildings.iter().find(|b| b.owner_id == p && b.kind == 0).unwrap().id;
        assert_eq!(w.apply_command(p, ClientMessage::UpgradeBuilding { building_id: hq_id }), None);
        assert_eq!(w.apply_command(p, ClientMessage::UpgradeBuilding { building_id: hq_id }), None);

        let (cx3, cy3, r3) = w.base_bounding_circle(p).unwrap();
        assert!((cx3 - 3800.0).abs() < 0.5 && cy3.abs() < 0.5);
        assert!(r3 > 147.0 && r3 < 155.0, "unexpected Lv3 r={r3}");

        // Add a Node (kind 5) at hex (2, 0) expanding to +X, plus a Lv3 turret to test max-level code
        let (nx, ny) = super::hex_to_rel(2, 0);
        let node_id = w.alloc_entity_id();
        w.buildings.push(Building {
            id: node_id,
            owner_id: p,
            kind: 5,
            level: 3,
            meta: 0,
            rel_x: nx,
            rel_y: ny,
            hp: 500,
            max_hp: 500,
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
        });
        w.invalidate_base_grid(p);

        // Upgrading an already Lv3 non-HQ building must return code 6 (max level), NOT code 9
        assert_eq!(
            w.apply_command(p, ClientMessage::UpgradeBuilding { building_id: node_id }),
            Some(6),
            "Lv3 building must return max-level error code 6"
        );

        let (cx_n, cy_n, r_n) = w.base_bounding_circle(p).unwrap();
        assert!(cx_n > 3800.0 + 45.0, "center should shift +X with Node, got cx={cx_n}");
        assert!(cy_n.abs() < 1.0);
        assert!(r_n > 200.0, "radius should grow to enclose Node wing, got r={r_n}");

        // Verify every open hex vertex of the expanded base lies strictly inside the bounding circle
        let open = w.collect_player_open_large_hexes(p);
        for (q, r) in open {
            for c in 0..6_u8 {
                let (vx, vy) = super::hex_vertex(q, r, c);
                let d = ((3800.0 + vx) - cx_n).hypot(vy - cy_n);
                assert!(d <= r_n + 0.1, "hex vertex ({vx},{vy}) outside bounding circle: d={d} > r={r_n}");
            }
        }

        // Spawn a garrison drone inside the Node wing and step: it must move outside the expanded base radius
        let uid = w.alloc_entity_id();
        w.units.push(Unit {
            id: uid,
            owner_id: p,
            kind: 0,
            squad: 0,
            x: 3800.0 + nx,
            y: 0.0,
            vx: 0.0,
            vy: 0.0,
            hp: 125,
            max_hp: 125,
            attack_cooldown_left: 0.0,
            last_hit_by: None,
            last_hit_src: SRC_UNKNOWN,
            regen_accum: 0.0,
            home_id: 0,
            knockback_vx: 0.0,
            knockback_vy: 0.0,
            target_id: 0,
            target_idx: 0,
            target_is_building: false,
            is_reinforce: false,
        });
        for _ in 0..80 {
            let _ = w.step(0.05);
        }
        let (ux, uy) = {
            let u = w.units.iter().find(|u| u.id == uid).unwrap();
            (u.x, u.y)
        };
        let (final_cx, final_cy, final_r) = w.base_bounding_circle(p).unwrap();
        let dist_from_center = (ux - final_cx).hypot(uy - final_cy);
        assert!(
            dist_from_center >= final_r + 10.0,
            "garrison drone must orbit outside expanded base radius: d={dist_from_center}, base_r={final_r}"
        );
    }

    #[test]
    fn essence_orbs_collected_by_drones_and_base_and_snapshot_encodes_u32_beacon_and_orbs() {
        let mut w = test_world();
        let p = w.add_player("Collector".into(), None, 0, 0);
        w.players.get_mut(&p).unwrap().trophies = 0.0;
        w.zones.get_mut(&p).unwrap().x = 0.0;
        w.zones.get_mut(&p).unwrap().y = 0.0;
        w.zones.get_mut(&p).unwrap().radius = 95.0;

        // 1. Place a 100_000 HP Ring 3 Beacon + 1 visible orb + 1 fog-hidden orb -> verify binary snapshot
        let bcn_id = w.alloc_entity_id();
        w.materialize_attractor(PendingAttractor {
            id: bcn_id,
            x: 3600.0,
            y: 0.0,
            ring: 3,
            max_hp: 100_000,
            radius: 36.0,
            remaining_sec: 0.0,
            total_sec: 20.0,
        });
        let vis_orb_id = w.alloc_entity_id();
        w.essence_orbs.push(EssenceOrb {
            id: vis_orb_id,
            x: 200.0,
            y: 0.0,
            vx: 0.0,
            vy: 0.0,
            amount: 45.0,
            age: 1.0,
            ttl: 90.0,
        });
        let fog_orb_id = w.alloc_entity_id();
        w.essence_orbs.push(EssenceOrb {
            id: fog_orb_id,
            x: 3500.0,
            y: 0.0,
            vx: 0.0,
            vy: 0.0,
            amount: 99.0,
            age: 1.0,
            ttl: 90.0,
        });

        let meta = w.compute_snapshot_shared_meta();
        let bytes = w.encode_snapshot_for_player(p, &meta).unwrap();
        let mut pos = crate::protocol::SNAPSHOT_HEADER_BYTES;
        let z_cnt = u16::from_le_bytes([bytes[pos], bytes[pos + 1]]) as usize;
        pos += 2 + z_cnt * crate::protocol::SNAPSHOT_ZONE_BYTES;
        let b_cnt = u16::from_le_bytes([bytes[pos], bytes[pos + 1]]) as usize;
        pos += 2 + b_cnt * crate::protocol::SNAPSHOT_BUILDING_BYTES;
        let u_cnt = u16::from_le_bytes([bytes[pos], bytes[pos + 1]]) as usize;
        pos += 2 + u_cnt * crate::protocol::SNAPSHOT_UNIT_BYTES;
        let p_cnt = u16::from_le_bytes([bytes[pos], bytes[pos + 1]]) as usize;
        pos += 2 + p_cnt * crate::protocol::SNAPSHOT_PROJECTILE_BYTES;
        let tp_cnt = u16::from_le_bytes([bytes[pos], bytes[pos + 1]]) as usize;
        pos += 2 + tp_cnt * crate::protocol::SNAPSHOT_TELEPORT_BYTES;
        let attr_cnt = u16::from_le_bytes([bytes[pos], bytes[pos + 1]]) as usize;
        pos += 2;
        assert_eq!(attr_cnt, 1);
        let snap_hp = u32::from_le_bytes([bytes[pos + 12], bytes[pos + 13], bytes[pos + 14], bytes[pos + 15]]);
        let snap_max_hp = u32::from_le_bytes([bytes[pos + 16], bytes[pos + 17], bytes[pos + 18], bytes[pos + 19]]);
        assert_eq!(snap_hp, 100_000);
        assert_eq!(snap_max_hp, 100_000);
        pos += attr_cnt * crate::protocol::SNAPSHOT_ATTRACTOR_BYTES;
        let heat_cnt = u16::from_le_bytes([bytes[pos], bytes[pos + 1]]) as usize;
        pos += 2 + heat_cnt * crate::protocol::SNAPSHOT_HEAT_BYTES;
        let ess_cnt = u16::from_le_bytes([bytes[pos], bytes[pos + 1]]) as usize;
        pos += 2;
        assert_eq!(ess_cnt, 1, "only the visible orb should be sent through Fog of War");
        let snap_eid = u32::from_le_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]]);
        let snap_eamt = u16::from_le_bytes([bytes[pos + 12], bytes[pos + 13]]);
        assert_eq!(snap_eid, vis_orb_id);
        assert_eq!(snap_eamt, 45);

        // 2. Base magnetic collection: orb near base perimeter gets vacuumed into player.trophies
        w.essence_orbs.clear();
        let base_orb_id = w.alloc_entity_id();
        w.essence_orbs.push(EssenceOrb {
            id: base_orb_id,
            x: 140.0, // within base magnet range (95 + 76 = 171)
            y: 0.0,
            vx: 0.0,
            vy: 0.0,
            amount: 120.0,
            age: 0.5,
            ttl: 90.0,
        });
        for _ in 0..10 {
            let _ = w.step(0.05);
        }
        assert!(w.essence_orbs.is_empty(), "base should magnet-collect nearby orb");
        assert_eq!(w.players[&p].trophies, 120.0);

        // 3. Drone magnetic collection: orb far from base gets vacuumed by a combat drone
        let uid = w.alloc_entity_id();
        w.units.push(Unit {
            id: uid,
            owner_id: p,
            kind: 0,
            squad: 1,
            x: 1500.0,
            y: 0.0,
            vx: 0.0,
            vy: 0.0,
            hp: 125,
            max_hp: 125,
            attack_cooldown_left: 0.0,
            last_hit_by: None,
            last_hit_src: SRC_UNKNOWN,
            regen_accum: 0.0,
            home_id: 0,
            knockback_vx: 0.0,
            knockback_vy: 0.0,
            target_id: 0,
            target_idx: 0,
            target_is_building: false,
            is_reinforce: false,
        });
        let drone_orb_id = w.alloc_entity_id();
        w.essence_orbs.push(EssenceOrb {
            id: drone_orb_id,
            x: 1538.0, // within Raider magnet range (8.5 + 48 = 56.5)
            y: 0.0,
            vx: 0.0,
            vy: 0.0,
            amount: 85.0,
            age: 0.5,
            ttl: 90.0,
        });
        for _ in 0..10 {
            let _ = w.step(0.05);
        }
        assert!(w.essence_orbs.is_empty(), "drone should magnet-collect nearby orb");
        assert_eq!(w.players[&p].trophies, 205.0);
    }

    #[test]
    fn node_and_engine_exponential_pricing_hive_punishment_and_bot_respawn() {
        let mut w = test_world();

        // 1. Node & Engine exponential pricing (higher base, smoother 1.45x curve)
        assert_eq!(w.node_trophy_cost(0), 240.0);
        assert_eq!(w.node_trophy_cost(1), 348.0);
        assert_eq!(w.node_trophy_cost(2), 505.0);
        assert_eq!(w.engine_trophy_cost(0), 55.0);
        assert_eq!(w.engine_trophy_cost(1), 80.0);
        assert_eq!(w.engine_trophy_cost(2), 116.0);

        // Verify building 2 engines charges 55 then 80 Essence
        let p = w.add_player("Engineer".into(), None, 0, 0);
        w.players.get_mut(&p).unwrap().energy = 2000.0;
        w.players.get_mut(&p).unwrap().trophies = 200.0;
        let (e1x, e1y) = super::hex_to_rel(1, 0);
        let (e2x, e2y) = super::hex_to_rel(-1, 0);
        assert_eq!(
            w.apply_command(p, ClientMessage::Build { building_kind: 6, rel_x: e1x, rel_y: e1y }),
            None
        );
        assert_eq!(w.players[&p].trophies, 145.0);
        assert_eq!(
            w.apply_command(p, ClientMessage::Build { building_kind: 6, rel_x: e2x, rel_y: e2y }),
            None
        );
        assert_eq!(w.players[&p].trophies, 65.0);

        // 2. Fortified Hive + immediate punitive dispatch when Lv1 player builds > 3 generators
        w.config.pve.hive_count = 1;
        w.hive_respawn_accum = 0.0;
        let _ = w.step(0.05);
        let hive_id = w
            .players
            .values()
            .find(|pl| pl.is_hive)
            .expect("hive spawned")
            .id;
        let hive_turrets = w
            .buildings
            .iter()
            .filter(|b| b.owner_id == hive_id && b.kind == 2 && b.hp > 0)
            .count();
        let hive_barracks = w
            .buildings
            .iter()
            .filter(|b| b.owner_id == hive_id && b.kind == 3 && b.hp > 0)
            .count();
        assert!(hive_turrets >= 3, "Hive must have defensive turrets, got {hive_turrets}");
        assert!(hive_barracks >= 3, "Hive must have 3+ barracks, got {hive_barracks}");

        // Give Hive garrison drones so it can immediately punish a greedy Lv1 player
        let hz = w.zones[&hive_id].clone();
        for _ in 0..4 {
            let uid = w.alloc_entity_id();
            w.units.push(Unit {
                id: uid,
                owner_id: hive_id,
                kind: 0,
                squad: 0,
                x: hz.x + 120.0,
                y: hz.y,
                vx: 0.0,
                vy: 0.0,
                hp: 125,
                max_hp: 125,
                attack_cooldown_left: 0.0,
                last_hit_by: None,
                last_hit_src: SRC_UNKNOWN,
                regen_accum: 0.0,
                home_id: 0,
                knockback_vx: 0.0,
                knockback_vy: 0.0,
                target_id: 0,
                target_idx: 0,
                target_is_building: false,
                is_reinforce: false,
            });
        }

        // Greedy Lv1 player far away builds 4 generators -> Hive immediately dispatches punitive squad
        let greedy = w.add_player("GreedyLv1".into(), None, 0, 0);
        w.zones.get_mut(&greedy).unwrap().x = -1200.0;
        w.zones.get_mut(&greedy).unwrap().y = 900.0;
        w.players.get_mut(&greedy).unwrap().energy = 500.0;
        let _ = w.ensure_base_grid(greedy);
        let rh_pts: Vec<(f32, f32)> = w.base_grid_cache[&greedy]
            .free_rhombuses
            .iter()
            .take(4)
            .map(|r| r.1)
            .collect();
        for (rx, ry) in rh_pts {
            assert_eq!(
                w.apply_command(greedy, ClientMessage::Build { building_kind: 1, rel_x: rx, rel_y: ry }),
                None
            );
        }
        let _ = w.step(0.05);
        assert!(
            !w.players[&hive_id].squads.is_empty(),
            "Hive must immediately dispatch a punitive squad against Lv1 player with >3 generators"
        );

        // 3. Online bot startup seeding across rings (pre-upgraded) vs Ring 1 Lv1 respawn on death
        let mut wb = test_world();
        wb.config.world.bot_count = 15;
        wb.sim_fair_respawn = false;
        let _ = wb.step(0.05);
        let r3_bot = wb
            .players
            .values()
            .find(|pl| pl.is_bot && pl.hq_level == 3)
            .expect("startup should seed Ring 3 Lv3 bots")
            .id;
        let r3_buildings = wb
            .buildings
            .iter()
            .filter(|b| b.owner_id == r3_bot && b.hp > 0)
            .count();
        assert!(
            r3_buildings >= 8,
            "Startup Ring 3 bot should have pre-built upgraded base, got {r3_buildings} buildings"
        );

        // Kill the Ring 3 bot -> replacement must respawn at HQ Lv1 in Ring 1 (center of map)
        let before_ids: std::collections::HashSet<u32> = wb.players.keys().copied().collect();
        wb.remove_player(r3_bot);
        let _ = wb.step(0.05);
        let new_bot_id = *wb
            .players
            .keys()
            .find(|id| !before_ids.contains(id))
            .expect("dead bot should respawn");
        let new_bot = &wb.players[&new_bot_id];
        let new_z = &wb.zones[&new_bot_id];
        assert_eq!(new_bot.hq_level, 1, "Respawned bot must start at HQ Lv1");
        assert_eq!(new_bot.trophies, 0.0, "Respawned bot must start with 0 Essence");
        assert_eq!(
            wb.ring_for_radius(new_z.x.hypot(new_z.y)),
            1,
            "Respawned bot must spawn in Ring 1 center"
        );
    }

    #[test]
    fn archer_costs_2_supply_single_squad_patrol_and_strict_placement() {
        let mut w = test_world();
        assert_eq!(w.unit_supply_cost(0), 1, "Raider must weigh 1 slot");
        assert_eq!(w.unit_supply_cost(1), 2, "Archer must weigh 2 slots");
        assert_eq!(w.unit_supply_cost(2), 3, "Titan must weigh 3 slots");

        let p = w.add_player("Commander".into(), None, 0, 0);
        assert_eq!(
            w.players[&p].reinforce_squad,
            Some(1),
            "Reinforce must be enabled by default for players"
        );
        w.players.get_mut(&p).unwrap().energy = 2000.0;

        // Strict placement: building twice on the exact same hex must fail with code 3 instead of snapping 60px away
        let (hx, hy) = super::hex_to_rel(1, 0);
        assert_eq!(
            w.apply_command(p, ClientMessage::Build { building_kind: 2, rel_x: hx, rel_y: hy }),
            None
        );
        assert_eq!(
            w.apply_command(p, ClientMessage::Build { building_kind: 2, rel_x: hx, rel_y: hy }),
            Some(3),
            "Duplicate build on occupied hex must be rejected instead of snapping to neighbor"
        );

        // Single-squad control: sending drones far puts them in squad 1; dropping near base returns them to patrol (squad 0)
        let pz = w.zones[&p].clone();
        let uid = w.alloc_entity_id();
        w.units.push(Unit {
            id: uid,
            owner_id: p,
            kind: 0,
            squad: 0,
            x: pz.x + 120.0,
            y: pz.y,
            vx: 0.0,
            vy: 0.0,
            hp: 125,
            max_hp: 125,
            attack_cooldown_left: 0.0,
            last_hit_by: None,
            last_hit_src: SRC_UNKNOWN,
            regen_accum: 0.0,
            home_id: 0,
            knockback_vx: 0.0,
            knockback_vy: 0.0,
            target_id: 0,
            target_idx: 0,
            target_is_building: false,
            is_reinforce: false,
        });
        let _ = w.apply_command(
            p,
            ClientMessage::SetSquadTarget {
                squad: 1,
                target_x: pz.x + 900.0,
                target_y: pz.y,
                focus_building_id: 0,
            },
        );
        assert_eq!(w.units.iter().find(|u| u.id == uid).unwrap().squad, 1);
        assert!(w.players[&p].squads.contains_key(&1));

        // Drop drones near base -> automatically returns to patrol mode (squad 0) and clears order
        let _ = w.apply_command(
            p,
            ClientMessage::SetSquadTarget {
                squad: 1,
                target_x: pz.x + 50.0,
                target_y: pz.y,
                focus_building_id: 0,
            },
        );
        assert_eq!(w.units.iter().find(|u| u.id == uid).unwrap().squad, 0);
        assert!(w.players[&p].squads.is_empty());
        assert_eq!(w.players[&p].reinforce_squad, Some(1));

        // Turn reinforce OFF: retargeting squad 1 must NOT pull newly spawned squad 0 base drones
        let _ = w.apply_command(
            p,
            ClientMessage::ArmyCommand {
                squad: 0,
                mode: 2,
                target_x: 0.0,
                target_y: 0.0,
            },
        );
        assert_eq!(w.players[&p].reinforce_squad, None);
        // Dispatch uid from Base (squad=0) -> enters squad 1
        let _ = w.apply_command(
            p,
            ClientMessage::SetSquadTarget {
                squad: 0,
                target_x: pz.x + 800.0,
                target_y: pz.y,
                focus_building_id: 0,
            },
        );
        assert_eq!(w.units.iter().find(|u| u.id == uid).unwrap().squad, 1);
        // Add a fresh base drone (squad 0) while reinforce is OFF
        let base_uid = w.alloc_entity_id();
        w.units.push(Unit {
            id: base_uid,
            owner_id: p,
            kind: 0,
            squad: 0,
            x: pz.x + 110.0,
            y: pz.y,
            vx: 0.0,
            vy: 0.0,
            hp: 125,
            max_hp: 125,
            attack_cooldown_left: 0.0,
            last_hit_by: None,
            last_hit_src: SRC_UNKNOWN,
            regen_accum: 0.0,
            home_id: 0,
            knockback_vx: 0.0,
            knockback_vy: 0.0,
            target_id: 0,
            target_idx: 0,
            target_is_building: false,
            is_reinforce: false,
        });
        // Retarget squad 1 -> base_uid MUST stay on base (squad 0)
        let _ = w.apply_command(
            p,
            ClientMessage::SetSquadTarget {
                squad: 1,
                target_x: pz.x + 1000.0,
                target_y: pz.y + 200.0,
                focus_building_id: 0,
            },
        );
        assert_eq!(w.units.iter().find(|u| u.id == uid).unwrap().squad, 1);
        assert_eq!(
            w.units.iter().find(|u| u.id == base_uid).unwrap().squad,
            0,
            "With reinforce OFF, retargeting squad 1 must leave base drones in squad 0"
        );
        // Dispatching from Base (squad 0) commits all current drones (including base_uid) into squad 1
        let _ = w.apply_command(
            p,
            ClientMessage::SetSquadTarget {
                squad: 0,
                target_x: pz.x + 1100.0,
                target_y: pz.y,
                focus_building_id: 0,
            },
        );
        assert_eq!(w.units.iter().find(|u| u.id == base_uid).unwrap().squad, 1);

        // Shield physical bounce: enemy drone flying into a shielded base gets pushed & bounced outside shield_r
        let defender = w.add_player("Shielded".into(), None, 0, 0);
        w.zones.get_mut(&defender).unwrap().x = 2000.0;
        w.zones.get_mut(&defender).unwrap().y = 0.0;
        w.players.get_mut(&defender).unwrap().spawn_protection_left = 20.0;
        let dz = w.zones[&defender].clone();
        let intruder_id = w.alloc_entity_id();
        w.units.push(Unit {
            id: intruder_id,
            owner_id: p,
            kind: 0,
            squad: 1,
            x: dz.x + dz.radius, // inside shield radius (dz.radius + 18)
            y: dz.y,
            vx: -100.0,
            vy: 0.0,
            hp: 125,
            max_hp: 125,
            attack_cooldown_left: 0.0,
            last_hit_by: None,
            last_hit_src: SRC_UNKNOWN,
            regen_accum: 0.0,
            home_id: 0,
            knockback_vx: 0.0,
            knockback_vy: 0.0,
            target_id: 0,
            target_idx: 0,
            target_is_building: false,
            is_reinforce: false,
        });
        let _ = w.step(0.05);
        let intruder = w.units.iter().find(|u| u.id == intruder_id).unwrap();
        let dist_after = (intruder.x - dz.x).hypot(intruder.y - dz.y);
        assert!(
            dist_after >= dz.radius + 18.0 + 8.5,
            "Enemy drone must bounce outside circular shield, got dist={dist_after}"
        );
    }
}
