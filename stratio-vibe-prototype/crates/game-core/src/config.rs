use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub const MAX_KIND_SLOTS: usize = 8;

#[derive(Debug, Clone, Copy)]
pub struct UnitFastStats {
    pub radius: f32,
    pub hp: f32,
    pub damage: f32,
    pub attack_cooldown_sec: f32,
    pub speed: f32,
    pub range: f32,
    pub aggro_range: f32,
    pub cost: f32,
    pub supply_cost: u16,
    pub spawn_interval_mult: f32,
    pub projectile_speed: f32,
    pub recoil_unit: f32,
    pub bounce_building: f32,
    pub coll_bounce_building: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BalanceConfig {
    pub world: WorldConfig,
    pub buildings: HashMap<String, BuildingConfig>,
    pub units: HashMap<String, UnitConfig>,
    #[serde(default)]
    pub pve: PveConfig,
    #[serde(skip)]
    building_by_kind_cache: [Option<BuildingConfig>; MAX_KIND_SLOTS],
    #[serde(skip)]
    unit_by_kind_cache: [Option<UnitConfig>; MAX_KIND_SLOTS],
    #[serde(skip)]
    caches_built: bool,
}

impl BalanceConfig {
    pub fn from_json(raw: &str) -> Result<Self, serde_json::Error> {
        let mut cfg: Self = serde_json::from_str(raw)?;
        cfg.rebuild_caches();
        Ok(cfg)
    }

    pub fn rebuild_caches(&mut self) {
        self.building_by_kind_cache = std::array::from_fn(|_| None);
        for b in self.buildings.values() {
            let idx = usize::from(b.kind_id);
            if idx < MAX_KIND_SLOTS {
                self.building_by_kind_cache[idx] = Some(b.clone());
            }
        }
        self.unit_by_kind_cache = std::array::from_fn(|_| None);
        for u in self.units.values() {
            let idx = usize::from(u.kind_id);
            if idx < MAX_KIND_SLOTS {
                self.unit_by_kind_cache[idx] = Some(u.clone());
            }
        }
        self.caches_built = true;
    }

    #[inline]
    pub fn building_by_kind(&self, kind_id: u8) -> Option<&BuildingConfig> {
        if self.caches_built {
            let idx = usize::from(kind_id);
            if idx < MAX_KIND_SLOTS {
                return self.building_by_kind_cache[idx].as_ref();
            }
        }
        self.buildings.values().find(|b| b.kind_id == kind_id)
    }

    #[inline]
    pub fn unit_by_kind(&self, kind_id: u8) -> Option<&UnitConfig> {
        if self.caches_built {
            let idx = usize::from(kind_id);
            if idx < MAX_KIND_SLOTS {
                return self.unit_by_kind_cache[idx].as_ref();
            }
        }
        self.units.values().find(|u| u.kind_id == kind_id)
    }

    #[inline]
    pub fn unit_fast_stats(&self, kind_id: u8) -> UnitFastStats {
        if let Some(c) = self.unit_by_kind(kind_id) {
            UnitFastStats {
                radius: c.radius,
                hp: c.hp,
                damage: c.damage,
                attack_cooldown_sec: c.attack_cooldown_sec,
                speed: c.speed,
                range: if kind_id == 1 && c.range <= 0.0 {
                    175.0
                } else {
                    c.range
                },
                aggro_range: c.aggro_range,
                cost: c.cost.max(0.0),
                supply_cost: c.supply_cost.max(1),
                spawn_interval_mult: c.spawn_interval_mult.max(0.1),
                projectile_speed: c.projectile_speed,
                recoil_unit: c.recoil_unit,
                bounce_building: c.bounce_building,
                coll_bounce_building: c.coll_bounce_building,
            }
        } else {
            match kind_id {
                1 => UnitFastStats {
                    radius: 9.5,
                    hp: 145.0,
                    damage: 35.0,
                    attack_cooldown_sec: 0.73,
                    speed: 175.0,
                    range: 265.0,
                    aggro_range: 350.0,
                    cost: 18.0,
                    supply_cost: 2,
                    spawn_interval_mult: 1.25,
                    projectile_speed: 540.0,
                    recoil_unit: 0.0,
                    bounce_building: 0.0,
                    coll_bounce_building: 240.0,
                },
                2 => UnitFastStats {
                    radius: 14.0,
                    hp: 1050.0,
                    damage: 75.0,
                    attack_cooldown_sec: 0.85,
                    speed: 150.0,
                    range: 0.0,
                    aggro_range: 290.0,
                    cost: 75.0,
                    supply_cost: 3,
                    spawn_interval_mult: 2.4,
                    projectile_speed: 0.0,
                    recoil_unit: 110.0,
                    bounce_building: 175.0,
                    coll_bounce_building: 155.0,
                },
                _ => UnitFastStats {
                    radius: 8.5,
                    hp: 80.0,
                    damage: 13.0,
                    attack_cooldown_sec: 0.48,
                    speed: 255.0,
                    range: 0.0,
                    aggro_range: 290.0,
                    cost: 12.0,
                    supply_cost: 1,
                    spawn_interval_mult: 1.0,
                    projectile_speed: 0.0,
                    recoil_unit: 195.0,
                    bounce_building: 290.0,
                    coll_bounce_building: 240.0,
                },
            }
        }
    }

    #[inline]
    pub fn node_trophy_cost(&self, existing_nodes: i32) -> f32 {
        let cfg = self.building_by_kind(5);
        let base = cfg
            .and_then(|c| c.levels.first())
            .map(|l| l.trophy_cost)
            .filter(|&v| v > 0.0)
            .unwrap_or(240.0);
        let mult = cfg
            .map(|c| c.effects.node_cost_mult)
            .filter(|&v| v > 0.0)
            .unwrap_or(1.45);
        (base * mult.powi(existing_nodes)).round()
    }

    #[inline]
    pub fn engine_trophy_cost(&self, existing_engines: i32) -> f32 {
        let cfg = self.building_by_kind(6);
        let base = cfg
            .and_then(|c| c.levels.first())
            .map(|l| l.trophy_cost)
            .filter(|&v| v > 0.0)
            .unwrap_or(55.0);
        let mult = cfg
            .map(|c| c.effects.engine_cost_mult)
            .filter(|&v| v > 0.0)
            .unwrap_or(1.45);
        (base * mult.powi(existing_engines)).round()
    }

    #[inline]
    pub fn node_hex_radius(&self) -> i32 {
        self.building_by_kind(5)
            .map(|c| c.effects.node_hex_radius)
            .filter(|&r| r > 0)
            .unwrap_or(1)
    }

    #[inline]
    pub fn beacon_ext_radius(&self) -> f32 {
        (self.node_hex_radius().max(1) as f32) * self.world.hex_size * 1.7320508
    }

    pub fn turret_mode_stats(&self, level: u8, mode: u8) -> Option<TurretModeLevelConfig> {
        let cfg = self.building_by_kind(2)?;
        if let Some(m) = cfg.modes.iter().find(|m| m.mode_id == mode) {
            if level >= m.min_level {
                let idx = (level as usize).saturating_sub(m.min_level.max(1) as usize);
                if let Some(st) = m.levels.get(idx).or_else(|| m.levels.last()) {
                    return Some(st.clone());
                }
            }
        }
        // Fallback to Autocannon (mode 0) or legacy BuildingLevelConfig
        if mode != 0 {
            if let Some(m) = cfg.modes.iter().find(|m| m.mode_id == 0) {
                let idx = (level as usize).saturating_sub(m.min_level.max(1) as usize);
                if let Some(st) = m.levels.get(idx).or_else(|| m.levels.last()) {
                    return Some(st.clone());
                }
            }
        }
        let lvl = cfg.levels.get((level as usize).saturating_sub(1))?;
        Some(TurretModeLevelConfig {
            damage: lvl.damage,
            fire_rate: lvl.fire_rate,
            range: lvl.range,
            projectile_speed: lvl.projectile_speed,
            shot_cost: lvl.shot_cost,
            splash_radius: lvl.splash_radius,
            splash_dmg_ratio: if lvl.splash_radius > 0.0 { 0.5 } else { 0.0 },
            building_dmg_mult: self.world.turret_building_dmg_mult.max(0.1),
        })
    }

    #[inline]
    pub fn hq_zone_radius(&self, level: u8) -> f32 {
        if level <= 1 {
            self.world.zone_base_radius
        } else {
            self.world.zone_lv2_radius
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorldConfig {
    pub map_radius: f32,
    pub tick_rate: u8,
    pub spawn_protection_sec: f32,
    pub zone_base_radius: f32,
    pub zone_repulsion_strength: f32,
    pub sell_refund_ratio: f32,
    pub starting_energy: f32,
    #[serde(default = "default_ring1_radius")]
    pub ring1_radius: f32,
    #[serde(default = "default_ring2_radius")]
    pub ring2_radius: f32,
    #[serde(default = "default_gravity_pull")]
    pub gravity_pull_strength: f32,
    #[serde(default = "default_hq_upgrade_shield_sec")]
    pub hq_upgrade_shield_sec: f32,
    #[serde(default = "default_ruin_block_sec")]
    pub ruin_block_sec: f32,
    #[serde(default = "default_repair_energy_per_hp")]
    pub repair_energy_per_hp: f32,
    #[serde(default = "default_repair_full_duration_sec")]
    pub repair_full_duration_sec: f32,
    #[serde(default = "default_tp_base")]
    pub teleport_base_cost: f32,
    #[serde(default = "default_tp_module")]
    pub teleport_module_cost: f32,
    #[serde(default = "default_tp_dist")]
    pub teleport_dist_factor: f32,
    #[serde(default = "default_tp_ring")]
    pub teleport_ring_penalty: f32,
    #[serde(default = "default_tp_charge_sec")]
    pub teleport_charge_sec: f32,
    #[serde(default = "default_max_base_speed")]
    pub max_base_speed: f32,
    #[serde(default = "default_turret_building_dmg_mult")]
    pub turret_building_dmg_mult: f32,
    #[serde(default = "default_turret_reconfig_sec")]
    pub turret_reconfig_sec: f32,
    #[serde(default = "default_raider_fortified_dmg_mult")]
    pub raider_fortified_dmg_mult: f32,
    #[serde(default = "default_raider_generator_dmg_mult")]
    pub raider_generator_dmg_mult: f32,
    #[serde(default = "default_drone_kill_score_mult")]
    pub drone_kill_score_mult: f32,
    #[serde(default = "default_module_kill_score_mult")]
    pub module_kill_score_mult: f32,
    #[serde(default = "default_tp_patrol_pull_speed")]
    pub teleport_patrol_pull_speed: f32,
    #[serde(default = "default_tp_zone_clearance")]
    pub teleport_zone_clearance: f32,
    #[serde(default = "default_tp_node_clearance")]
    pub teleport_node_clearance: f32,
    #[serde(default = "default_turret_vision_per_turret")]
    pub turret_vision_per_turret: f32,
    #[serde(default = "default_turret_vision_cap")]
    pub turret_vision_cap: f32,
    #[serde(default = "default_minimap_leader_min_score")]
    pub minimap_leader_min_score: u32,
    #[serde(default = "default_cross_ring_drone_speed_step")]
    pub cross_ring_drone_speed_step: f32,
    #[serde(default = "default_cross_ring_drone_dps_per_tier")]
    pub cross_ring_drone_dps_per_tier: f32,
    #[serde(default = "default_lv1_spawn_max_radius")]
    pub lv1_spawn_max_radius: f32,
    #[serde(default = "default_intruder_detect_bonus")]
    pub intruder_detect_bonus: f32,
    #[serde(default = "default_camera_wasd_speed")]
    pub camera_wasd_speed: f32,
    #[serde(default = "default_hex_size")]
    pub hex_size: f32,
    #[serde(default = "default_zone_lv2_radius")]
    pub zone_lv2_radius: f32,
    #[serde(default = "default_ring_margin")]
    pub ring_margin: f32,
    #[serde(default = "default_base_vision_extra")]
    pub base_vision_extra: f32,
    #[serde(default = "default_node_vision_extra")]
    pub node_vision_extra: f32,
    #[serde(default = "default_unit_vision_radius")]
    pub unit_vision_radius: f32,
    #[serde(default = "default_server_fog_pad")]
    pub server_fog_pad: f32,
    #[serde(default = "default_trophy_sell_refund_ratio")]
    pub trophy_sell_refund_ratio: f32,
    #[serde(default = "default_unit_kill_energy_refund_ratio")]
    pub unit_kill_energy_refund_ratio: f32,
    #[serde(default = "default_kill_energy_overcap_mult")]
    pub kill_energy_overcap_mult: f32,
    #[serde(default = "default_ring3_kill_bonus")]
    pub ring3_kill_bonus: f32,
    #[serde(default = "default_max_essence_orbs")]
    pub max_essence_orbs: usize,
    #[serde(default = "default_orb_ttl_sec")]
    pub orb_ttl_sec: f32,
    #[serde(default = "default_orb_pickup_delay_sec")]
    pub orb_pickup_delay_sec: f32,
    #[serde(default = "default_orb_drone_magnet_extra")]
    pub orb_drone_magnet_extra: f32,
    #[serde(default = "default_orb_drone_pickup_extra")]
    pub orb_drone_pickup_extra: f32,
    #[serde(default = "default_orb_base_magnet_extra")]
    pub orb_base_magnet_extra: f32,
    #[serde(default = "default_orb_base_pickup_extra")]
    pub orb_base_pickup_extra: f32,
    #[serde(default = "default_combat_heat_cluster_radius")]
    pub combat_heat_cluster_radius: f32,
    #[serde(default = "default_combat_heat_max_power")]
    pub combat_heat_max_power: f32,
    #[serde(default = "default_combat_heat_max_spots")]
    pub combat_heat_max_spots: usize,
    #[serde(default = "default_combat_heat_delay_sec")]
    pub combat_heat_delay_sec: f32,
    #[serde(default = "default_combat_heat_ttl_sec")]
    pub combat_heat_ttl_sec: f32,
    #[serde(default = "default_building_kill_energy_refund_ratio")]
    pub building_kill_energy_refund_ratio: f32,
    #[serde(default = "default_hq_kill_energy_min")]
    pub hq_kill_energy_min: f32,
    #[serde(default = "default_hq_kill_score_by_level")]
    pub hq_kill_score_by_level: [f32; 3],
    #[serde(default = "default_hq_kill_trophy_base_by_level")]
    pub hq_kill_trophy_base_by_level: [f32; 3],
    #[serde(default = "default_hq_kill_trophy_vault_share")]
    pub hq_kill_trophy_vault_share: f32,
    #[serde(default = "default_module_kill_trophy_energy_ratio")]
    pub module_kill_trophy_energy_ratio: f32,
    #[serde(default = "default_special_module_kill_trophy_ratio")]
    pub special_module_kill_trophy_ratio: f32,
    #[serde(default = "default_node_kill_score")]
    pub node_kill_score: f32,
    #[serde(default = "default_cascade_kill_reward_mult")]
    pub cascade_kill_reward_mult: f32,
    #[serde(default)]
    pub bot_count: usize,
}

fn default_ring1_radius() -> f32 {
    2050.0
}
fn default_ring2_radius() -> f32 {
    3300.0
}
fn default_gravity_pull() -> f32 {
    900.0
}
fn default_hq_upgrade_shield_sec() -> f32 {
    15.0
}
fn default_ruin_block_sec() -> f32 {
    3.0
}
fn default_repair_energy_per_hp() -> f32 {
    0.35
}
fn default_repair_full_duration_sec() -> f32 {
    10.0
}
fn default_tp_base() -> f32 {
    27.0
}
fn default_tp_module() -> f32 {
    8.0
}
fn default_tp_dist() -> f32 {
    0.05
}
fn default_tp_ring() -> f32 {
    0.08
}
fn default_tp_charge_sec() -> f32 {
    1.05
}
fn default_max_base_speed() -> f32 {
    155.0
}
fn default_turret_building_dmg_mult() -> f32 {
    1.30
}
fn default_turret_reconfig_sec() -> f32 {
    3.5
}
fn default_raider_fortified_dmg_mult() -> f32 {
    0.45
}
fn default_raider_generator_dmg_mult() -> f32 {
    1.70
}
fn default_drone_kill_score_mult() -> f32 {
    0.04
}
fn default_module_kill_score_mult() -> f32 {
    0.20
}
fn default_tp_patrol_pull_speed() -> f32 {
    320.0
}
fn default_tp_zone_clearance() -> f32 {
    40.0
}
fn default_tp_node_clearance() -> f32 {
    50.0
}
fn default_turret_vision_per_turret() -> f32 {
    20.0
}
fn default_turret_vision_cap() -> f32 {
    240.0
}
fn default_minimap_leader_min_score() -> u32 {
    1400
}
fn default_cross_ring_drone_speed_step() -> f32 {
    0.25
}
fn default_cross_ring_drone_dps_per_tier() -> f32 {
    0.09
}
fn default_lv1_spawn_max_radius() -> f32 {
    1350.0
}
fn default_intruder_detect_bonus() -> f32 {
    900.0
}
fn default_camera_wasd_speed() -> f32 {
    650.0
}
fn default_hex_size() -> f32 {
    34.0
}
fn default_zone_lv2_radius() -> f32 {
    145.0
}
fn default_ring_margin() -> f32 {
    60.0
}
fn default_base_vision_extra() -> f32 {
    360.0
}
fn default_node_vision_extra() -> f32 {
    220.0
}
fn default_unit_vision_radius() -> f32 {
    360.0
}
fn default_server_fog_pad() -> f32 {
    36.0
}
fn default_trophy_sell_refund_ratio() -> f32 {
    0.5
}
fn default_unit_kill_energy_refund_ratio() -> f32 {
    0.35
}
fn default_kill_energy_overcap_mult() -> f32 {
    1.25
}
fn default_ring3_kill_bonus() -> f32 {
    1.2
}
fn default_max_essence_orbs() -> usize {
    1200
}
fn default_orb_ttl_sec() -> f32 {
    90.0
}
fn default_orb_pickup_delay_sec() -> f32 {
    0.40
}
fn default_orb_drone_magnet_extra() -> f32 {
    48.0
}
fn default_orb_drone_pickup_extra() -> f32 {
    14.0
}
fn default_orb_base_magnet_extra() -> f32 {
    76.0
}
fn default_orb_base_pickup_extra() -> f32 {
    18.0
}
fn default_combat_heat_cluster_radius() -> f32 {
    320.0
}
fn default_combat_heat_max_power() -> f32 {
    12.0
}
fn default_combat_heat_max_spots() -> usize {
    16
}
fn default_combat_heat_delay_sec() -> f32 {
    1.2
}
fn default_combat_heat_ttl_sec() -> f32 {
    7.5
}
fn default_building_kill_energy_refund_ratio() -> f32 {
    0.60
}
fn default_hq_kill_energy_min() -> f32 {
    140.0
}
fn default_hq_kill_score_by_level() -> [f32; 3] {
    [400.0, 650.0, 1000.0]
}
fn default_hq_kill_trophy_base_by_level() -> [f32; 3] {
    [100.0, 200.0, 350.0]
}
fn default_hq_kill_trophy_vault_share() -> f32 {
    0.25
}
fn default_module_kill_trophy_energy_ratio() -> f32 {
    0.04
}
fn default_special_module_kill_trophy_ratio() -> f32 {
    0.20
}
fn default_node_kill_score() -> f32 {
    220.0
}
fn default_cascade_kill_reward_mult() -> f32 {
    0.5
}


#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuildingConfig {
    pub kind_id: u8,
    pub name: String,
    pub radius: f32,
    #[serde(default)]
    pub max_per_player: Option<u32>,
    pub levels: Vec<BuildingLevelConfig>,
    #[serde(default)]
    pub modes: Vec<TurretModeConfig>,
    #[serde(default)]
    pub effects: BuildingEffectsConfig,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TurretModeConfig {
    pub mode_id: u8,
    #[serde(default)]
    pub name: String,
    #[serde(default = "default_min_level")]
    pub min_level: u8,
    pub levels: Vec<TurretModeLevelConfig>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TurretModeLevelConfig {
    pub damage: f32,
    pub fire_rate: f32,
    pub range: f32,
    pub projectile_speed: f32,
    #[serde(default)]
    pub shot_cost: f32,
    #[serde(default)]
    pub splash_radius: f32,
    #[serde(default)]
    pub splash_dmg_ratio: f32,
    #[serde(default = "default_building_dmg_mult")]
    pub building_dmg_mult: f32,
}

fn default_min_level() -> u8 {
    1
}
fn default_building_dmg_mult() -> f32 {
    1.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuildingLevelConfig {
    pub cost: f32,
    #[serde(default)]
    pub trophy_cost: f32,
    #[serde(default)]
    pub energy_cap: f32,
    pub hp: u32,
    #[serde(default)]
    pub income_per_sec: f32,
    #[serde(default)]
    pub fire_rate: f32,
    #[serde(default)]
    pub damage: f32,
    #[serde(default)]
    pub range: f32,
    #[serde(default)]
    pub projectile_speed: f32,
    #[serde(default)]
    pub spawn_interval_sec: f32,
    #[serde(default)]
    pub unit_cap_bonus: u16,
    #[serde(default)]
    pub shot_cost: f32,
    #[serde(default)]
    pub splash_radius: f32,
    #[serde(default)]
    pub thrust: f32,
    #[serde(default)]
    pub mass: f32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BuildingEffectsConfig {
    #[serde(default = "default_node_hex_radius")]
    pub node_hex_radius: i32,
    #[serde(default = "default_node_cost_mult")]
    pub node_cost_mult: f32,
    #[serde(default = "default_engine_cost_mult")]
    pub engine_cost_mult: f32,
}

fn default_node_hex_radius() -> i32 {
    1
}

fn default_node_cost_mult() -> f32 {
    1.45
}

fn default_engine_cost_mult() -> f32 {
    1.45
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UnitConfig {
    pub kind_id: u8,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub cost: f32,
    pub radius: f32,
    pub hp: f32,
    pub damage: f32,
    pub attack_cooldown_sec: f32,
    pub speed: f32,
    #[serde(default)]
    pub range: f32,
    pub aggro_range: f32,
    #[serde(default = "default_supply_cost")]
    pub supply_cost: u16,
    #[serde(default = "default_spawn_interval_mult")]
    pub spawn_interval_mult: f32,
    #[serde(default)]
    pub projectile_speed: f32,
    #[serde(default)]
    pub recoil_unit: f32,
    #[serde(default)]
    pub bounce_building: f32,
    #[serde(default)]
    pub coll_bounce_building: f32,
}

fn default_supply_cost() -> u16 {
    1
}
fn default_spawn_interval_mult() -> f32 {
    1.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PveConfig {
    pub hive_count: usize,
    pub hive_hq_level: u8,
    pub hive_target_nodes: usize,
    pub hive_target_turrets: usize,
    pub hive_target_barracks: usize,
    pub hive_target_generators: usize,
    pub hive_energy_cap: f32,
    pub hive_regrow_interval_sec: f32,
    pub hive_respawn_sec: f32,
    pub hive_aggro_range: f32,
    pub hive_intruder_aggro_range: f32,
    pub hive_wave_size: usize,
    pub hive_greedy_lv1_gen_limit: usize,
    pub hive_hq_trophy_reward: f32,
    pub hive_hq_energy_reward: f32,
    pub hive_hq_score_reward: f32,
    pub hive_module_score_reward: f32,
    pub attractor_max_active: usize,
    pub attractor_initial_delay_sec: f32,
    pub attractor_spawn_interval_sec: f32,
    pub attractor_telegraph_sec: f32,
    pub attractor_hp: u32,
    pub attractor_hp_by_ring: [u32; 3],
    pub attractor_radius: f32,
    pub attractor_trophy_reward: f32,
    pub attractor_trophy_by_ring: [f32; 3],
    pub attractor_energy_reward: f32,
    pub attractor_energy_by_ring: [f32; 3],
    pub attractor_score_by_ring: [f32; 3],
}

impl Default for PveConfig {
    fn default() -> Self {
        Self {
            hive_count: 3,
            hive_hq_level: 2,
            hive_target_nodes: 0,
            hive_target_turrets: 3,
            hive_target_barracks: 3,
            hive_target_generators: 8,
            hive_energy_cap: 900.0,
            hive_regrow_interval_sec: 2.5,
            hive_respawn_sec: 25.0,
            hive_aggro_range: 650.0,
            hive_intruder_aggro_range: 1300.0,
            hive_wave_size: 6,
            hive_greedy_lv1_gen_limit: 3,
            hive_hq_trophy_reward: 90.0,
            hive_hq_energy_reward: 240.0,
            hive_hq_score_reward: 300.0,
            hive_module_score_reward: 50.0,
            attractor_max_active: 2,
            attractor_initial_delay_sec: 18.0,
            attractor_spawn_interval_sec: 45.0,
            attractor_telegraph_sec: 20.0,
            attractor_hp: 20000,
            attractor_hp_by_ring: [10000, 20000, 38000],
            attractor_radius: 36.0,
            attractor_trophy_reward: 800.0,
            attractor_trophy_by_ring: [400.0, 800.0, 1400.0],
            attractor_energy_reward: 700.0,
            attractor_energy_by_ring: [350.0, 700.0, 1200.0],
            attractor_score_by_ring: [300.0, 500.0, 750.0],
        }
    }
}
