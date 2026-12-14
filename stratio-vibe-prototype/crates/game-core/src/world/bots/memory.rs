use std::collections::HashMap;

use crate::types::{BotKnownTarget, EntityId, PlayerId, Zone};

use super::super::World;

const MEMORY_TTL_SEC: f32 = 40.0;

#[derive(Debug, Clone, Copy)]
pub(super) struct OwnBuildingInfo {
    pub id: EntityId,
    pub kind: u8,
    pub level: u8,
    pub meta: u8,
    pub rel_x: f32,
    pub rel_y: f32,
    pub hp: u32,
    pub max_hp: u32,
    pub repairing: bool,
    pub reconfig_left_sec: f32,
    pub last_mode_switch_sec: f32,
}

#[derive(Debug, Clone, Copy)]
#[allow(dead_code)]
pub(super) struct VisibleEnemyUnit {
    pub owner_id: PlayerId,
    pub x: f32,
    pub y: f32,
    pub kind: u8,
    pub is_intruder: bool,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct VisibleAttractor {
    pub id: EntityId,
    pub x: f32,
    pub y: f32,
    pub hp: u32,
    pub max_hp: u32,
    pub telegraph_left_sec: f32,
}

/// Strictly fair snapshot-equivalent view for a single bot (zero direct World leaks).
#[allow(dead_code)]
pub(super) struct BotView {
    pub tick: u64,
    pub tick_rate: u32,
    pub own_zone: Zone,
    pub energy: f32,
    pub energy_cap: f32,
    pub trophies: f32,
    pub unit_cap: u16,
    pub hq_id: EntityId,
    pub hq_lvl: u8,
    pub hq_hp: u32,
    pub hq_max_hp: u32,
    pub own_total_hp: u32,
    pub own_total_max_hp: u32,
    pub survival_sec: f32,
    pub in_combat: bool,
    pub pending_teleport: bool,
    pub reinforce_squad: Option<u8>,

    pub own_buildings: Vec<OwnBuildingInfo>,
    pub own_ruins: Vec<(f32, f32)>,
    pub gens: usize,
    pub turrets: usize,
    pub barracks: usize,
    pub nodes: usize,
    pub engines: usize,
    pub base_speed: f32,
    pub base_move_target: Option<(f32, f32)>,
    pub base_focus_building_id: EntityId,
    pub combat_level_sum: u32,
    pub energy_income: f32,
    pub barrack_energy_drain: f32,
    pub turret_dps_drain: f32,
    pub own_turret_power: f32,

    pub vision_circles: Vec<(f32, f32, f32)>,
    pub own_units_count: usize,
    pub own_unit_slots: usize,
    pub own_raiders: usize,
    pub own_archers: usize,
    pub own_titans: usize,
    pub own_combat_power: f32,
    pub active_squad_power: f32,
    pub active_squad_slots: usize,
    pub defending_unit_power: f32,
    pub garrison_count: usize,
    pub live_squads: Vec<(u8, usize, f32, f32)>,
    pub squad_unit_positions: Vec<(f32, f32)>,

    /// Only enemies visible inside `vision_circles` (or global Top-3 / red fog / beacons / intruder wake)
    pub enemy_threat_power: f32,
    pub enemy_non_hive_threat_power: f32,
    pub enemy_hive_threat_power: f32,
    /// (pid, x, y, r, is_hive, shield_sec)
    pub visible_zones: Vec<(PlayerId, f32, f32, f32, bool, f32)>,
    /// (building_id, owner_id, kind, wx, wy, hp)
    pub visible_enemy_buildings: Vec<(EntityId, PlayerId, u8, f32, f32, u32)>,
    pub visible_enemy_turrets_count: usize,
    pub visible_enemy_engines_count: usize,
    pub visible_enemy_units: Vec<VisibleEnemyUnit>,
    pub attractors: Vec<VisibleAttractor>,
    pub red_fog: Vec<(f32, f32, f32)>, // (x, y, power)
    pub top3_positions: Vec<(PlayerId, f32, f32)>,
}

impl BotView {
    #[inline]
    pub fn has_vision(&self, tx: f32, ty: f32) -> bool {
        for &(cx, cy, cr) in &self.vision_circles {
            let dx = tx - cx;
            let dy = ty - cy;
            if dx * dx + dy * dy <= cr * cr {
                return true;
            }
        }
        false
    }

    #[inline]
    pub fn target_shield_sec(&self, tid: PlayerId, memory: &HashMap<PlayerId, BotKnownTarget>) -> f32 {
        if let Some(&(_, _, _, _, _, s)) = self.visible_zones.iter().find(|&&(z, _, _, _, _, _)| z == tid) {
            return s;
        }
        if let Some(kt) = memory.get(&tid) {
            let elapsed = (self.survival_sec - kt.observed_at_sec).max(0.0);
            return (kt.shield_sec - elapsed).max(0.0);
        }
        0.0
    }
}

impl World {
    /// Builds a strictly snapshot-parity `BotView` for `pid` and updates its `SpatialMemory`.
    pub(super) fn build_bot_view_and_update_memory(
        &self,
        pid: PlayerId,
        top3_ids: &[PlayerId],
        memory: &mut HashMap<PlayerId, BotKnownTarget>,
    ) -> Option<BotView> {
        let player = self.players.get(&pid)?;
        let own_zone = self.zones.get(&pid)?.clone();
        let energy_cap = self.energy_cap_for_player(pid);
        let ring1_r = self.config.world.ring1_radius;
        let ring2_r = self.config.world.ring2_radius;

        let mut own_buildings = Vec::with_capacity(24);
        let mut own_ruins = Vec::with_capacity(8);
        let mut hq_id = 0;
        let mut hq_lvl = player.hq_level;
        let mut hq_hp = 0;
        let mut hq_max_hp = 1;
        let mut own_total_hp = 0_u32;
        let mut own_total_max_hp = 0_u32;
        let mut gens = 0;
        let mut turrets = 0;
        let mut barracks = 0;
        let mut nodes = 0;
        let mut engines = 0;
        let mut combat_level_sum = 0_u32;
        let mut energy_income = 0.0_f32;
        let mut barrack_energy_drain = 0.0_f32;
        let mut turret_dps_drain = 0.0_f32;
        let mut own_turret_power = 0.0_f32;
        let mut vision_circles = Vec::with_capacity(24);

        let hq_cfg = self.config.building_by_kind(0);
        let gen_cfg = self.config.building_by_kind(1);
        let barrack_cfg = self.config.building_by_kind(3);
        let raider_s = self.config.unit_fast_stats(0);
        let archer_s = self.config.unit_fast_stats(1);
        let titan_s = self.config.unit_fast_stats(2);

        let node_vr = self.beacon_ext_radius() + self.config.world.node_vision_extra;
        let unit_vr = self.config.world.unit_vision_radius;

        for b in &self.buildings {
            if b.owner_id != pid {
                continue;
            }
            if b.hp == 0 {
                if b.ruin_left > 0.0 {
                    own_ruins.push((b.rel_x, b.rel_y));
                }
                continue;
            }
            own_total_hp = own_total_hp.saturating_add(b.hp);
            own_total_max_hp = own_total_max_hp.saturating_add(b.max_hp.max(1));
            own_buildings.push(OwnBuildingInfo {
                id: b.id,
                kind: b.kind,
                level: b.level,
                meta: b.meta,
                rel_x: b.rel_x,
                rel_y: b.rel_y,
                hp: b.hp,
                max_hp: b.max_hp,
                repairing: b.repair_left_sec > 0.0,
                reconfig_left_sec: b.reconfig_left_sec,
                last_mode_switch_sec: b.last_mode_switch_sec,
            });
            match b.kind {
                0 => {
                    hq_id = b.id;
                    hq_lvl = b.level;
                    hq_hp = b.hp;
                    hq_max_hp = b.max_hp.max(1);
                    if let Some(lvl) = hq_cfg.and_then(|c| c.levels.get(usize::from(b.level.saturating_sub(1)))) {
                        energy_income += lvl.income_per_sec;
                    }
                }
                1 => {
                    gens += 1;
                    if let Some(lvl) = gen_cfg.and_then(|c| c.levels.get(usize::from(b.level.saturating_sub(1)))) {
                        energy_income += lvl.income_per_sec;
                    }
                }
                2 => {
                    turrets += 1;
                    combat_level_sum += u32::from(b.level);
                    own_turret_power += match b.level {
                        1 => 4.2,
                        2 => 7.2,
                        _ => 11.5,
                    };
                    if let Some(st) = self.config.turret_mode_stats(b.level, b.meta & 0x03) {
                        turret_dps_drain += st.shot_cost * st.fire_rate;
                    }
                }
                3 => {
                    barracks += 1;
                    combat_level_sum += u32::from(b.level);
                    if let Some(lvl) = barrack_cfg.and_then(|c| c.levels.get(usize::from(b.level.saturating_sub(1)))) {
                        let utype = (b.meta >> 2) & 0x07;
                        let (ucost, mult) = match utype {
                            1 if b.level >= 2 => (archer_s.cost, archer_s.spawn_interval_mult),
                            2 if b.level >= 3 => (titan_s.cost, titan_s.spawn_interval_mult),
                            _ => (raider_s.cost, raider_s.spawn_interval_mult),
                        };
                        let iv = (lvl.spawn_interval_sec * mult).max(0.5);
                        barrack_energy_drain += ucost / iv;
                    }
                }
                5 => {
                    nodes += 1;
                    combat_level_sum += u32::from(b.level);
                    vision_circles.push((own_zone.x + b.rel_x, own_zone.y + b.rel_y, node_vr));
                }
                6 => {
                    engines += 1;
                }
                _ => {}
            }
        }
        let base_vr = self.base_vision_radius(pid, own_zone.radius);
        vision_circles.push((own_zone.x, own_zone.y, base_vr));

        let mut own_units_count = 0_usize;
        let mut own_unit_slots = 0_usize;
        let mut own_raiders = 0_usize;
        let mut own_archers = 0_usize;
        let mut own_titans = 0_usize;
        let mut own_combat_power = 0.0_f32;
        let mut active_squad_power = 0.0_f32;
        let mut active_squad_slots = 0_usize;
        let mut defending_unit_power = 0.0_f32;
        let mut garrison_count = 0_usize;
        let mut live_squads: Vec<(u8, usize, f32, f32)> = Vec::new();
        let mut squad_unit_positions: Vec<(f32, f32)> = Vec::new();
        let def_r2 = (own_zone.radius + 260.0) * (own_zone.radius + 260.0);

        for u in &self.units {
            if u.owner_id != pid || u.hp == 0 {
                continue;
            }
            let (power, slots) = match u.kind {
                2 => {
                    own_titans += 1;
                    (4.2_f32, 3_usize)
                }
                1 => {
                    own_archers += 1;
                    (1.35, 2_usize)
                }
                _ => {
                    own_raiders += 1;
                    (1.0, 1_usize)
                }
            };
            own_units_count += 1;
            own_unit_slots += slots;
            own_combat_power += power;
            let dx = u.x - own_zone.x;
            let dy = u.y - own_zone.y;
            if dx * dx + dy * dy <= def_r2 {
                defending_unit_power += power;
            }
            let dup = vision_circles.iter().any(|&(cx, cy, _)| {
                let vdx = u.x - cx;
                let vdy = u.y - cy;
                vdx * vdx + vdy * vdy <= 95.0 * 95.0
            });
            if !dup {
                vision_circles.push((u.x, u.y, unit_vr));
            }
            if u.squad == 0 {
                garrison_count += 1;
            } else {
                active_squad_power += power;
                active_squad_slots += slots;
                squad_unit_positions.push((u.x, u.y));
                if let Some(sq) = live_squads.iter_mut().find(|s| s.0 == u.squad) {
                    sq.1 += 1;
                    sq.2 += u.x;
                    sq.3 += u.y;
                } else {
                    live_squads.push((u.squad, 1, u.x, u.y));
                }
            }
        }
        for sq in &mut live_squads {
            let inv = 1.0 / sq.1 as f32;
            sq.2 *= inv;
            sq.3 *= inv;
        }
        live_squads.sort_unstable_by_key(|&(sq, _, _, _)| sq);

        // Build strictly snapshot-parity enemy view
        let viewer_ring = Self::ring_for_radius_with(own_zone.x.hypot(own_zone.y), ring1_r, ring2_r);
        let intruder_r = base_vr + self.config.world.intruder_detect_bonus;
        let intruder_r2 = intruder_r * intruder_r;
        let threat_r = if player.is_in_combat() {
            own_zone.radius + 280.0
        } else {
            own_zone.radius + 120.0
        };
        let threat_r2 = threat_r * threat_r;

        // Precompute visible enemy zone centers/radii strictly within vision_circles (zero fog-of-war leaks)
        let mut visible_zone_geom: HashMap<PlayerId, (f32, f32, f32)> = HashMap::new();
        for (&zid, ez) in &self.zones {
            if zid == pid {
                continue;
            }
            let in_vis = vision_circles.iter().any(|&(cx, cy, cr)| {
                let dx = ez.x - cx;
                let dy = ez.y - cy;
                let lim = cr + ez.radius;
                dx * dx + dy * dy <= lim * lim
            });
            if in_vis {
                visible_zone_geom.insert(zid, (ez.x, ez.y, ez.radius));
            }
        }

        let mut enemy_threat_power = 0.0_f32;
        let mut enemy_non_hive_threat_power = 0.0_f32;
        let mut enemy_hive_threat_power = 0.0_f32;
        let mut visible_enemy_units = Vec::new();
        let mut visible_def_power: HashMap<PlayerId, f32> = HashMap::new();

        for u in &self.units {
            if u.owner_id == 0 || u.owner_id == pid || u.hp == 0 {
                continue;
            }
            let in_vis = vision_circles.iter().any(|&(cx, cy, cr)| {
                let dx = u.x - cx;
                let dy = u.y - cy;
                dx * dx + dy * dy <= (cr + 12.0) * (cr + 12.0)
            });
            let is_intruder = self
                .players
                .get(&u.owner_id)
                .filter(|op| !op.is_hive && op.hq_level >= 2)
                .is_some_and(|op| {
                    let dr = Self::ring_for_radius_with(u.x.hypot(u.y), ring1_r, ring2_r);
                    op.hq_level > dr
                        && (dr == viewer_ring || {
                            let dx = u.x - own_zone.x;
                            let dy = u.y - own_zone.y;
                            dx * dx + dy * dy <= intruder_r2
                        })
                });
            if !in_vis && !is_intruder {
                continue;
            }
            let power = match u.kind {
                2 => 4.2_f32,
                1 => 1.35,
                _ => 1.0,
            };
            visible_enemy_units.push(VisibleEnemyUnit {
                owner_id: u.owner_id,
                x: u.x,
                y: u.y,
                kind: u.kind,
                is_intruder,
            });
            if in_vis {
                let dx = u.x - own_zone.x;
                let dy = u.y - own_zone.y;
                if dx * dx + dy * dy <= threat_r2 {
                    enemy_threat_power += power;
                    if self.players.get(&u.owner_id).is_some_and(|op| op.is_hive) {
                        enemy_hive_threat_power += power;
                    } else {
                        enemy_non_hive_threat_power += power;
                    }
                }
                if let Some(&(ezx, ezy, ezr)) = visible_zone_geom.get(&u.owner_id) {
                    let edx = u.x - ezx;
                    let edy = u.y - ezy;
                    let edr = ezr + 260.0;
                    if edx * edx + edy * edy <= edr * edr {
                        *visible_def_power.entry(u.owner_id).or_insert(0.0) += power;
                    }
                }
            }
        }

        // Scan visible buildings & global attractors (active + 20s spawn telegraphs, snapshot parity)
        let mut attractors = Vec::new();
        let mut visible_enemy_buildings = Vec::new();
        let mut visible_enemy_turrets_count = 0_usize;
        let mut visible_enemy_engines_count = 0_usize;
        // (hq_lvl, hq_hp, hq_max, gens, turrets, turret_pwr, saw_hq)
        let mut vis_b_stats: HashMap<PlayerId, (u8, u32, u32, u16, u16, f32, bool)> = HashMap::new();
        for b in &self.buildings {
            if b.hp == 0 {
                continue;
            }
            if b.owner_id == 0 && b.kind == 6 {
                attractors.push(VisibleAttractor {
                    id: b.id,
                    x: b.rel_x,
                    y: b.rel_y,
                    hp: b.hp,
                    max_hp: b.max_hp,
                    telegraph_left_sec: 0.0,
                });
                continue;
            }
            if b.owner_id == pid {
                continue;
            }
            let Some(ez) = self.zones.get(&b.owner_id) else {
                continue;
            };
            let bx = ez.x + b.rel_x;
            let by = ez.y + b.rel_y;
            let in_vis = vision_circles.iter().any(|&(cx, cy, cr)| {
                let dx = bx - cx;
                let dy = by - cy;
                let lim = cr + 28.0;
                dx * dx + dy * dy <= lim * lim
            });
            if !in_vis {
                continue;
            }
            visible_enemy_buildings.push((b.id, b.owner_id, b.kind, bx, by, b.hp));
            if b.kind == 2 {
                visible_enemy_turrets_count += 1;
            } else if b.kind == 6 {
                visible_enemy_engines_count += 1;
            }
            let e = vis_b_stats
                .entry(b.owner_id)
                .or_insert((1, 1400, 1400, 0, 0, 0.0, false));
            match b.kind {
                0 => {
                    e.0 = b.level;
                    e.1 = b.hp;
                    e.2 = b.max_hp.max(1);
                    e.6 = true;
                }
                1 => e.3 += 1,
                2 => {
                    e.4 += 1;
                    e.5 += match b.level {
                        1 => 4.2,
                        2 => 7.2,
                        _ => 11.5,
                    };
                }
                _ => {}
            }
        }
        for pa in &self.pending_attractors {
            attractors.push(VisibleAttractor {
                id: pa.id,
                x: pa.x,
                y: pa.y,
                hp: 0,
                max_hp: pa.max_hp,
                telegraph_left_sec: pa.remaining_sec,
            });
        }

        // Visible zones + global Top-3 positions (strictly deterministic order)
        let mut z_ids: Vec<PlayerId> = self.zones.keys().copied().collect();
        z_ids.sort_unstable();
        let mut visible_zones = Vec::new();
        let mut top3_positions = Vec::new();
        let now_sec = player.survival_sec;

        for zid in z_ids {
            if zid == pid {
                continue;
            }
            let Some(ez) = self.zones.get(&zid) else {
                continue;
            };
            let Some(ep) = self.players.get(&zid) else {
                continue;
            };
            let in_vis = vision_circles.iter().any(|&(cx, cy, cr)| {
                let dx = ez.x - cx;
                let dy = ez.y - cy;
                let lim = cr + ez.radius;
                dx * dx + dy * dy <= lim * lim
            });
            let is_top3 = top3_ids.contains(&zid);
            if is_top3 {
                top3_positions.push((zid, ez.x, ez.y));
            }
            if in_vis {
                let shield_sec = ep.spawn_protection_left.max(0.0);
                visible_zones.push((
                    zid,
                    ez.x,
                    ez.y,
                    ez.radius,
                    ep.is_hive,
                    shield_sec,
                ));
                let center_in_vis = vision_circles.iter().any(|&(cx, cy, cr)| {
                    let dx = ez.x - cx;
                    let dy = ez.y - cy;
                    dx * dx + dy * dy <= cr * cr
                });
                let est_lvl = if ez.radius >= 180.0 {
                    3
                } else if ez.radius >= 125.0 {
                    2
                } else {
                    1
                };
                let (mut ehq_lvl, mut ehq_hp, mut ehq_max, egens, mut eturs, mut etur, saw_hq) =
                    vis_b_stats
                        .get(&zid)
                        .copied()
                        .unwrap_or((est_lvl, 1400, 1400, 0, 0, 0.0, false));
                // V10: On partial edge glimpse without seeing HQ, preserve known HQ level/HP instead of overwriting with Lv1 1400/1400
                if !saw_hq {
                    if let Some(prev) = memory.get(&zid) {
                        if prev.is_full_intel && (now_sec - prev.observed_at_sec) <= 18.0 {
                            ehq_lvl = prev.hq_lvl;
                            ehq_hp = prev.hq_hp;
                            ehq_max = prev.hq_max_hp;
                        } else {
                            ehq_lvl = est_lvl;
                        }
                    } else {
                        ehq_lvl = est_lvl;
                    }
                }
                // Avoid downgrading known turret count on a partial edge glimpse without seeing base center
                if !center_in_vis {
                    if let Some(prev) = memory.get(&zid) {
                        if prev.is_full_intel && (now_sec - prev.observed_at_sec) <= 12.0 {
                            eturs = eturs.max(prev.turrets);
                            etur = etur.max(prev.turret_power);
                        }
                    }
                }
                let edef = visible_def_power.get(&zid).copied().unwrap_or(0.0);
                memory.insert(
                    zid,
                    BotKnownTarget {
                        x: ez.x,
                        y: ez.y,
                        hq_lvl: ehq_lvl,
                        hq_hp: ehq_hp,
                        hq_max_hp: ehq_max,
                        gens: egens,
                        turrets: eturs,
                        turret_power: etur,
                        defending_unit_power: edef,
                        trophies: 0.0, // Never peek enemy trophies (snapshot parity)
                        observed_at_sec: now_sec,
                        is_full_intel: true,
                        is_hive: ep.is_hive,
                        shield_sec,
                    },
                );
            } else if is_top3 {
                // Only position + coarse radius estimate (no hidden building/trophy peeks)
                let keep_fresh = memory
                    .get(&zid)
                    .is_some_and(|k| k.is_full_intel && (now_sec - k.observed_at_sec) <= 18.0);
                if !keep_fresh {
                    let est_lvl = if ez.radius >= 180.0 {
                        3
                    } else if ez.radius >= 125.0 {
                        2
                    } else {
                        1
                    };
                    memory.insert(
                        zid,
                        BotKnownTarget {
                            x: ez.x,
                            y: ez.y,
                            hq_lvl: est_lvl,
                            hq_hp: 2000,
                            hq_max_hp: 2000,
                            gens: u16::from(est_lvl) * 3,
                            turrets: u16::from(est_lvl) * 2,
                            turret_power: f32::from(est_lvl) * 4.5,
                            defending_unit_power: f32::from(est_lvl) * 3.0,
                            trophies: 0.0,
                            observed_at_sec: now_sec,
                            is_full_intel: false,
                            is_hive: false,
                            shield_sec: 0.0,
                        },
                    );
                }
            }
        }

        // V6: Invalidate vanished/dead targets immediately when their last known position is under direct vision,
        // and decay stale spatial memory by TTL.
        memory.retain(|&tid, kt| {
            if (now_sec - kt.observed_at_sec) > MEMORY_TTL_SEC {
                return false;
            }
            if !visible_zone_geom.contains_key(&tid) {
                let spot_in_vis = vision_circles.iter().any(|&(cx, cy, cr)| {
                    let dx = kt.x - cx;
                    let dy = kt.y - cy;
                    dx * dx + dy * dy <= cr * cr
                });
                if spot_in_vis {
                    return false;
                }
            }
            true
        });

        // Global red fog (same visibility rule as snapshot.rs)
        let world_now = self.elapsed_sec;
        let red_fog: Vec<(f32, f32, f32)> = self
            .combat_heats
            .iter()
            .filter(|h| world_now >= h.show_at_sec && world_now < h.until_sec && h.power >= 2.2)
            .map(|h| (h.x, h.y, h.power))
            .collect();

        Some(BotView {
            tick: u64::from(self.tick),
            tick_rate: u32::from(self.config.world.tick_rate.max(1)),
            own_zone,
            energy: player.energy,
            energy_cap,
            trophies: player.trophies,
            unit_cap: player.unit_cap,
            hq_id,
            hq_lvl,
            hq_hp,
            hq_max_hp,
            own_total_hp,
            own_total_max_hp: own_total_max_hp.max(1),
            survival_sec: player.survival_sec,
            in_combat: player.is_in_combat(),
            pending_teleport: player.pending_teleport.is_some(),
            reinforce_squad: player.reinforce_squad,
            own_buildings,
            own_ruins,
            gens,
            turrets,
            barracks,
            nodes,
            engines,
            base_speed: self.base_speed_of(pid),
            base_move_target: player.base_move_target,
            base_focus_building_id: player.base_focus_building_id,
            combat_level_sum,
            energy_income,
            barrack_energy_drain,
            turret_dps_drain,
            own_turret_power,
            vision_circles,
            own_units_count,
            own_unit_slots,
            own_raiders,
            own_archers,
            own_titans,
            own_combat_power,
            active_squad_power,
            active_squad_slots,
            defending_unit_power,
            garrison_count,
            live_squads,
            squad_unit_positions,
            enemy_threat_power,
            enemy_non_hive_threat_power,
            enemy_hive_threat_power,
            visible_zones,
            visible_enemy_buildings,
            visible_enemy_turrets_count,
            visible_enemy_engines_count,
            visible_enemy_units,
            attractors,
            red_fog,
            top3_positions,
        })
    }
}
