use std::collections::HashMap;
use std::f32::consts::TAU;

use rand::Rng;

use crate::telemetry::SRC_UNKNOWN;
use crate::types::{EntityId, EssenceOrb, PlayerId, Unit};

use super::World;

impl World {
    pub(super) fn recompute_unit_cap(&mut self, player_id: PlayerId) {
        let mut cap: u16 = 0;
        for b in &self.buildings {
            if b.owner_id == player_id && b.hp > 0 {
                if let Some(cfg) = self.config.building_by_kind(b.kind) {
                    if let Some(lvl) = cfg.levels.get((b.level as usize).saturating_sub(1)) {
                        cap = cap.saturating_add(lvl.unit_cap_bonus);
                    }
                }
            }
        }
        if let Some(p) = self.players.get_mut(&player_id) {
            p.unit_cap = cap;
        }
    }

    #[inline]
    pub(super) fn hq_level_of(&self, player_id: PlayerId) -> u8 {
        self.players
            .get(&player_id)
            .map(|p| p.hq_level)
            .unwrap_or(1)
    }

    pub(super) fn energy_cap_for_hq(&self, hq_lvl: u8) -> f32 {
        let cfg_cap = self
            .config
            .building_by_kind(0)
            .and_then(|c| c.levels.get(usize::from(hq_lvl.saturating_sub(1))))
            .map(|l| l.energy_cap)
            .unwrap_or(0.0);
        if cfg_cap > 0.0 {
            cfg_cap
        } else {
            self.config.world.starting_energy
        }
    }

    pub(super) fn energy_cap_for_player(&self, player_id: PlayerId) -> f32 {
        if self.players.get(&player_id).is_some_and(|p| p.is_hive) {
            return self.config.pve.hive_energy_cap.max(100.0);
        }
        let hq_lvl = self.hq_level_of(player_id);
        let mut cap = self.energy_cap_for_hq(hq_lvl);
        if let Some(gen_cfg) = self.config.building_by_kind(1) {
            for b in &self.buildings {
                if b.owner_id == player_id && b.kind == 1 && b.hp > 0 {
                    if let Some(lvl) = gen_cfg.levels.get(usize::from(b.level.saturating_sub(1))) {
                        cap += lvl.energy_cap;
                    }
                }
            }
        }
        cap
    }

    pub(super) fn unit_supply_cost(&self, ukind: u8) -> u16 {
        self.config.unit_fast_stats(ukind).supply_cost
    }

    pub(super) fn unit_energy_cost(&self, ukind: u8) -> f32 {
        self.config.unit_fast_stats(ukind).cost
    }

    pub(super) fn grant_energy(&mut self, pid: PlayerId, amount: f32, cap_mult: f32) {
        if amount <= 0.0 {
            return;
        }
        let max_e = self.energy_cap_for_player(pid) * cap_mult;
        if let Some(p) = self.players.get_mut(&pid) {
            p.total_energy_earned += amount;
            if p.energy < max_e {
                p.energy = (p.energy + amount).min(max_e);
            }
        }
    }

    pub(super) fn grant_trophies(&mut self, pid: PlayerId, amount: f32) {
        if amount <= 0.0 {
            return;
        }
        if let Some(p) = self.players.get_mut(&pid) {
            p.trophies += amount;
        }
    }

    /// Spawns Slither.io-style collectible Essence orbs bursting outward from `(x, y)`.
    pub(super) fn spawn_essence_drops(
        &mut self,
        x: f32,
        y: f32,
        total_amount: f32,
        spread_radius: f32,
    ) {
        if total_amount <= 0.0 || !total_amount.is_finite() {
            return;
        }
        if self.metrics_enabled {
            self.metrics.essence_orbs_spawned_amount += f64::from(total_amount);
        }
        let max_essence_orbs = self.config.world.max_essence_orbs;
        let orb_ttl_sec = self.config.world.orb_ttl_sec;

        let raw_count: usize = if total_amount <= 5.0 {
            (total_amount.round() as usize).clamp(1, 2)
        } else if total_amount <= 20.0 {
            ((total_amount / 4.0).ceil() as usize).clamp(2, 6)
        } else if total_amount <= 100.0 {
            ((total_amount / 6.0).ceil() as usize).clamp(7, 18)
        } else if total_amount <= 500.0 {
            ((total_amount / 12.0).ceil() as usize).clamp(18, 45)
        } else {
            ((total_amount / 28.0).ceil() as usize).clamp(45, 90)
        };
        let count = raw_count.min(total_amount.floor().max(1.0) as usize).max(1);

        // Keep global orb count bounded without evicting high-value orbs
        if self.essence_orbs.len() + count > max_essence_orbs {
            let need_drop = (self.essence_orbs.len() + count) - max_essence_orbs;
            for _ in 0..need_drop {
                if self.essence_orbs.is_empty() {
                    break;
                }
                let mut worst_idx = 0;
                let mut worst_score = f32::INFINITY;
                for (idx, o) in self.essence_orbs.iter().enumerate() {
                    let score = o.amount * (o.ttl / orb_ttl_sec).max(0.05);
                    if score < worst_score {
                        worst_score = score;
                        worst_idx = idx;
                    }
                }
                let evicted = self.essence_orbs.swap_remove(worst_idx);
                if self.metrics_enabled {
                    self.metrics.essence_orbs_expired_amount += f64::from(evicted.amount);
                }
            }
        }

        // Generate slight organic per-orb weight variation while conserving exact total_amount
        let mut weights = Vec::with_capacity(count);
        let mut w_sum = 0.0_f32;
        for _ in 0..count {
            let w = if count == 1 {
                1.0
            } else {
                self.rng.gen_range(0.72_f32..1.28_f32)
            };
            weights.push(w);
            w_sum += w;
        }

        let map_lim = (self.config.world.map_radius - 24.0).max(100.0);
        let base_rot = self.rng.gen_range(0.0..TAU);
        let mut remaining = total_amount;

        for (i, w) in weights.into_iter().enumerate() {
            let amt = if i + 1 == count {
                remaining.max(1.0)
            } else {
                let share = (total_amount * (w / w_sum)).round().max(1.0);
                let clamped = share.min((remaining - (count - 1 - i) as f32).max(1.0));
                remaining = (remaining - clamped).max(0.0);
                clamped
            };
            let ang = base_rot
                + (i as f32) * (TAU / count as f32)
                + self.rng.gen_range(-0.26_f32..0.26_f32);
            // Uniform-area disk scatter so orbs spread cleanly across the full spread_radius
            let target_r = if count == 1 {
                self.rng.gen_range((spread_radius * 0.45)..=spread_radius)
            } else {
                let u = self.rng.gen_range(0.0_f32..1.0_f32).sqrt();
                spread_radius * (0.30 + 0.70 * u)
            };
            let r0 = (target_r * 0.18).min(24.0).max(3.0);
            let mut ox = x + ang.cos() * r0;
            let mut oy = y + ang.sin() * r0;
            let or = ox.hypot(oy);
            if or > map_lim && or > 0.001 {
                ox = ox / or * map_lim;
                oy = oy / or * map_lim;
            }
            // Calibrated to damp = exp(-4.4 * dt) at 20 TPS so orbs settle right near target_r
            let spd = ((target_r - r0).max(4.0)) * 3.95;
            let id = self.alloc_entity_id();
            self.essence_orbs.push(EssenceOrb {
                id,
                x: ox,
                y: oy,
                vx: ang.cos() * spd,
                vy: ang.sin() * spd,
                amount: amt,
                age: 0.0,
                ttl: orb_ttl_sec,
            });
        }
    }

    /// Advances Essence orb burst physics, magnetic pull, and pickup by drones and bases.
    pub(super) fn step_essence_orbs(&mut self, dt: f32) {
        if self.essence_orbs.is_empty() {
            return;
        }
        let pickup_delay_sec = self.config.world.orb_pickup_delay_sec;
        let drone_magnet_extra = self.config.world.orb_drone_magnet_extra;
        let drone_pickup_extra = self.config.world.orb_drone_pickup_extra;
        let base_magnet_extra = self.config.world.orb_base_magnet_extra;
        let base_pickup_extra = self.config.world.orb_base_pickup_extra;

        let map_lim = (self.config.world.map_radius - 24.0).max(100.0);
        let damp = (-4.4 * dt).exp();
        let raider_r = self.config.unit_fast_stats(0).radius;
        let archer_r = self.config.unit_fast_stats(1).radius;
        let titan_r = self.config.unit_fast_stats(2).radius;
        let max_drone_query = titan_r + drone_magnet_extra + 18.0;

        // Collect non-Hive base & expanded-module pickup zones
        let mut base_collectors: Vec<(PlayerId, f32, f32, f32, f32)> =
            Vec::with_capacity(self.zones.len() * 3);
        for (&pid, z) in &self.zones {
            if self.players.get(&pid).is_some_and(|p| !p.is_hive) {
                base_collectors.push((
                    pid,
                    z.x,
                    z.y,
                    z.radius + base_pickup_extra,
                    z.radius + base_magnet_extra,
                ));
            }
        }
        for b in &self.buildings {
            if b.hp == 0 || b.owner_id == 0 {
                continue;
            }
            if !self.players.get(&b.owner_id).is_some_and(|p| !p.is_hive) {
                continue;
            }
            let Some(z) = self.zones.get(&b.owner_id) else {
                continue;
            };
            // Only add buildings near or beyond the core zone radius (Nodes & expanded modules)
            let br = self
                .config
                .building_by_kind(b.kind)
                .map(|c| c.radius)
                .unwrap_or(24.0);
            if b.rel_x.hypot(b.rel_y) + br <= z.radius - 10.0 {
                continue;
            }
            base_collectors.push((
                b.owner_id,
                z.x + b.rel_x,
                z.y + b.rel_y,
                br + base_pickup_extra,
                br + base_magnet_extra,
            ));
        }

        let mut collected: Vec<(PlayerId, f32)> = Vec::new();
        let mut expired_amt: f64 = 0.0;
        let players = &self.players;
        let units = &self.units;
        let unit_grid = &self.unit_grid;

        self.essence_orbs.retain_mut(|orb| {
            orb.age += dt;
            orb.ttl -= dt;
            if orb.ttl <= 0.0 {
                expired_amt += f64::from(orb.amount);
                return false;
            }

            orb.x += orb.vx * dt;
            orb.y += orb.vy * dt;
            orb.vx *= damp;
            orb.vy *= damp;
            let r = orb.x.hypot(orb.y);
            if r > map_lim && r > 0.001 {
                orb.x = orb.x / r * map_lim;
                orb.y = orb.y / r * map_lim;
                orb.vx *= -0.3;
                orb.vy *= -0.3;
            }

            if orb.age < pickup_delay_sec {
                return true;
            }

            // Find nearest eligible non-Hive collector (drone or base) within magnet radius
            let mut best_collector: Option<(PlayerId, f32, f32, f32, f32, f32)> = None;
            // (pid, tx, ty, dist, pickup_r, magnet_r)

            for &(pid, bx, by, pickup_r, magnet_r) in &base_collectors {
                let dx = bx - orb.x;
                let dy = by - orb.y;
                let d2 = dx * dx + dy * dy;
                if d2 <= magnet_r * magnet_r {
                    let d = d2.sqrt();
                    let eff = (d - pickup_r).max(0.0);
                    let better = best_collector.is_none_or(|(_, _, _, bd, bpr, _)| {
                        eff < (bd - bpr).max(0.0)
                    });
                    if better {
                        best_collector = Some((pid, bx, by, d, pickup_r, magnet_r));
                    }
                }
            }

            unit_grid.for_each_in_radius(orb.x, orb.y, max_drone_query, |ui, _, _, _| {
                let Some(u) = units.get(ui) else {
                    return;
                };
                if u.hp == 0 || u.owner_id == 0 {
                    return;
                }
                if !players.get(&u.owner_id).is_some_and(|p| !p.is_hive) {
                    return;
                }
                let ur = match u.kind {
                    1 => archer_r,
                    2 => titan_r,
                    _ => raider_r,
                };
                let pickup_r = ur + drone_pickup_extra;
                let magnet_r = ur + drone_magnet_extra;
                let dx = u.x - orb.x;
                let dy = u.y - orb.y;
                let d2 = dx * dx + dy * dy;
                if d2 <= magnet_r * magnet_r {
                    let d = d2.sqrt();
                    let eff = (d - pickup_r).max(0.0);
                    let better = best_collector.is_none_or(|(_, _, _, bd, bpr, _)| {
                        eff < (bd - bpr).max(0.0)
                    });
                    if better {
                        best_collector = Some((u.owner_id, u.x, u.y, d, pickup_r, magnet_r));
                    }
                }
            });

            if let Some((pid, tx, ty, d, pickup_r, magnet_r)) = best_collector {
                if d <= pickup_r {
                    collected.push((pid, orb.amount));
                    return false;
                }
                let dx = tx - orb.x;
                let dy = ty - orb.y;
                let inv_d = 1.0 / d.max(0.001);
                let pull_t = (1.0 - (d - pickup_r) / (magnet_r - pickup_r).max(1.0)).clamp(0.0, 1.0);
                let pull_spd = 160.0 + 280.0 * pull_t;
                let step_d = (pull_spd * dt).min(d);
                orb.x += dx * inv_d * step_d;
                orb.y += dy * inv_d * step_d;
                if d - step_d <= pickup_r {
                    collected.push((pid, orb.amount));
                    return false;
                }
            }
            true
        });

        if self.metrics_enabled {
            self.metrics.essence_orbs_expired_amount += expired_amt;
        }
        for (pid, amt) in collected {
            if self.metrics_enabled {
                self.metrics.essence_orbs_collected_amount += f64::from(amt);
            }
            self.grant_trophies(pid, amt);
            if let Some(tl) = self.telemetry.as_mut() {
                tl.log_income(pid, 4, amt);
            }
        }
    }

    pub(super) fn building_build_cost(&self, kind: u8) -> f32 {
        self.config
            .building_by_kind(kind)
            .and_then(|c| c.levels.first())
            .map(|l| l.cost)
            .unwrap_or(9999.0)
    }

    pub(super) fn building_upgrade_cost(&self, kind: u8, cur_level: u8) -> Option<(f32, f32)> {
        let cfg = self.config.building_by_kind(kind)?;
        let next = cfg.levels.get(usize::from(cur_level))?;
        Some((next.cost, next.trophy_cost))
    }

    pub(super) fn step_income_and_spawning(&mut self, dt: f32) {
        // 1. Passive energy generation (clamped to HQ + generator tank cap)
        {
            let config = &self.config;
            let hq_cfg = config.building_by_kind(0);
            let gen_cfg = config.building_by_kind(1);
            let mut gen_cap_bonus: HashMap<PlayerId, f32> = HashMap::new();
            if let Some(gcfg) = gen_cfg {
                for b in &self.buildings {
                    if b.kind == 1 && b.hp > 0 {
                        if let Some(lvl) = gcfg.levels.get(usize::from(b.level.saturating_sub(1))) {
                            *gen_cap_bonus.entry(b.owner_id).or_insert(0.0) += lvl.energy_cap;
                        }
                    }
                }
            }
            let players = &mut self.players;
            let telemetry = &mut self.telemetry;
            for b in &self.buildings {
                if b.hp == 0 {
                    continue;
                }
                let (cfg_opt, src_slot) = match b.kind {
                    0 => (hq_cfg, 0_usize),
                    1 => (gen_cfg, 1_usize),
                    _ => continue,
                };
                let Some(cfg) = cfg_opt else {
                    continue;
                };
                let Some(lvl) = cfg.levels.get((b.level as usize).saturating_sub(1)) else {
                    continue;
                };
                if lvl.income_per_sec <= 0.0 {
                    continue;
                }
                let amount = lvl.income_per_sec * dt;
                if let Some(p) = players.get_mut(&b.owner_id) {
                    let max_e = if p.is_hive {
                        config.pve.hive_energy_cap.max(100.0)
                    } else {
                        let hq_lvl = p.hq_level;
                        let cfg_cap = hq_cfg
                            .and_then(|c| c.levels.get(usize::from(hq_lvl.saturating_sub(1))))
                            .map(|l| l.energy_cap)
                            .unwrap_or(0.0);
                        let base_cap = if cfg_cap > 0.0 {
                            cfg_cap
                        } else {
                            config.world.starting_energy
                        };
                        base_cap + gen_cap_bonus.get(&b.owner_id).copied().unwrap_or(0.0)
                    };
                    p.total_energy_earned += amount;
                    if p.energy < max_e {
                        p.energy = (p.energy + amount).min(max_e);
                    }
                }
                if self.metrics_enabled {
                    self.metrics.total_energy_earned_all += f64::from(amount);
                }
                if let Some(tl) = telemetry.as_mut() {
                    tl.log_income(b.owner_id, src_slot, amount);
                }
            }
        }

        // 2. Paid Barracks spawning (per-barrack local supply cap + global supply cap + unit energy cost)
        let raider = self.config.unit_fast_stats(0);
        let archer = self.config.unit_fast_stats(1);
        let titan = self.config.unit_fast_stats(2);

        let mut spawned_units: Vec<Unit> = Vec::new();
        {
            let config = &self.config;
            let Some(barrack_cfg) = config.building_by_kind(3) else {
                return;
            };
            let buildings = &mut self.buildings;
            let players = &mut self.players;
            let zones = &self.zones;
            let units = &self.units;
            let rng = &mut self.rng;

            let mut factory_supply_opt: Option<HashMap<EntityId, u16>> = None;

            for b in buildings.iter_mut() {
                if b.kind != 3 || (b.meta & 0x01) != 0 {
                    continue;
                }
                let Some(lvl) = barrack_cfg.levels.get((b.level as usize).saturating_sub(1)) else {
                    continue;
                };
                if lvl.spawn_interval_sec <= 0.0 || lvl.unit_cap_bonus == 0 {
                    continue;
                }

                b.cooldown_left -= dt;
                if b.cooldown_left > 0.0 {
                    continue;
                }

                let factory_supply = factory_supply_opt.get_or_insert_with(|| {
                    let mut fs: HashMap<EntityId, u16> = HashMap::new();
                    for u in units.iter() {
                        if u.owner_id != 0 && u.hp > 0 && u.home_id != 0 {
                            let sup = match u.kind {
                                0 => raider.supply_cost,
                                1 => archer.supply_cost,
                                2 => titan.supply_cost,
                                k => config
                                    .unit_by_kind(k)
                                    .map(|c| c.supply_cost.max(1))
                                    .unwrap_or(1),
                            };
                            *fs.entry(u.home_id).or_insert(0) += sup;
                        }
                    }
                    fs
                });

                let requested_type = (b.meta >> 2) & 0x07;
                let (ukind, raw_hp, u_cost, u_sup, cd_mult) = match requested_type {
                    1 if b.level >= 2 => (
                        1_u8,
                        archer.hp,
                        archer.cost,
                        archer.supply_cost,
                        archer.spawn_interval_mult,
                    ),
                    2 if b.level >= 3 => (
                        2_u8,
                        titan.hp,
                        titan.cost,
                        titan.supply_cost,
                        titan.spawn_interval_mult,
                    ),
                    _ => (
                        0_u8,
                        raider.hp,
                        raider.cost,
                        raider.supply_cost,
                        raider.spawn_interval_mult,
                    ),
                };

                let cur_factory_supply = factory_supply.get(&b.id).copied().unwrap_or(0);

                if let Some(p) = players.get_mut(&b.owner_id) {
                    if cur_factory_supply + u_sup <= lvl.unit_cap_bonus && p.energy >= u_cost {
                        if let Some(zone) = zones.get(&b.owner_id) {
                            let angle = rng.gen_range(0.0..TAU);
                            let offset = barrack_cfg.radius + 14.0;
                            let ux = zone.x + b.rel_x + angle.cos() * offset;
                            let uy = zone.y + b.rel_y + angle.sin() * offset;
                            let max_hp = raw_hp.round() as u16;
                            let spawn_squad = p
                                .reinforce_squad
                                .filter(|sid| p.squads.contains_key(sid))
                                .unwrap_or(0);
                            spawned_units.push(Unit {
                                id: 0,
                                owner_id: b.owner_id,
                                kind: ukind,
                                squad: spawn_squad,
                                x: ux,
                                y: uy,
                                vx: 0.0,
                                vy: 0.0,
                                hp: max_hp,
                                max_hp,
                                attack_cooldown_left: 0.0,
                                last_hit_by: None,
                                last_hit_src: SRC_UNKNOWN,
                                regen_accum: 0.0,
                                home_id: b.id,
                                knockback_vx: 0.0,
                                knockback_vy: 0.0,
                                target_id: 0,
                                target_idx: 0,
                                target_is_building: false,
                                is_reinforce: spawn_squad > 0,
                                last_attack_target_owner: 0,
                                last_attack_elapsed: -100.0,
                            });
                            *factory_supply.entry(b.id).or_insert(0) += u_sup;
                            p.energy -= u_cost;
                            b.cooldown_left = lvl.spawn_interval_sec * cd_mult;
                            continue;
                        }
                    }
                }
                b.cooldown_left = 0.0;
            }
        }

        if !spawned_units.is_empty() {
            for u in &mut spawned_units {
                u.id = self.alloc_entity_id();
            }
            self.units.extend(spawned_units);
        }
    }
}
