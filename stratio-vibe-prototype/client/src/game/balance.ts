import balanceJson from "../../../config/balance.json";

export interface BuildingLevelConfig {
  cost: number;
  trophy_cost?: number;
  energy_cap?: number;
  hp: number;
  income_per_sec?: number;
  fire_rate?: number;
  damage?: number;
  range?: number;
  projectile_speed?: number;
  spawn_interval_sec?: number;
  unit_cap_bonus?: number;
  shot_cost?: number;
  splash_radius?: number;
  mass?: number;
  thrust?: number;
}

export interface BuildingEffectsConfig {
  node_hex_radius?: number;
  node_cost_mult?: number;
  engine_cost_mult?: number;
}

export interface TurretModeLevelConfig {
  damage: number;
  fire_rate: number;
  range: number;
  projectile_speed: number;
  shot_cost?: number;
  splash_radius?: number;
  splash_dmg_ratio?: number;
  building_dmg_mult?: number;
}

export interface TurretModeConfig {
  mode_id: number;
  name: string;
  min_level: number;
  levels: TurretModeLevelConfig[];
}

export interface BuildingConfig {
  kind_id: number;
  name: string;
  radius: number;
  max_per_player?: number;
  levels: BuildingLevelConfig[];
  modes?: TurretModeConfig[];
  effects?: BuildingEffectsConfig;
}

export interface UnitConfig {
  kind_id: number;
  name: string;
  cost: number;
  radius: number;
  hp: number;
  damage: number;
  attack_cooldown_sec: number;
  speed: number;
  range?: number;
  aggro_range: number;
  supply_cost?: number;
}

export interface WorldBalanceConfig {
  map_radius: number;
  tick_rate: number;
  spawn_protection_sec: number;
  zone_base_radius: number;
  zone_repulsion_strength: number;
  sell_refund_ratio: number;
  starting_energy: number;
  ring1_radius: number;
  ring2_radius: number;
  gravity_pull_strength: number;
  hq_upgrade_shield_sec: number;
  ruin_block_sec?: number;
  repair_energy_per_hp: number;
  repair_full_duration_sec?: number;
  teleport_base_cost: number;
  teleport_module_cost: number;
  teleport_dist_factor: number;
  teleport_ring_penalty: number;
  teleport_charge_sec: number;
  max_base_speed?: number;
  turret_building_dmg_mult?: number;
  raider_fortified_dmg_mult?: number;
  raider_generator_dmg_mult?: number;
  teleport_patrol_pull_speed: number;
  teleport_zone_clearance: number;
  teleport_node_clearance: number;
  turret_vision_per_turret: number;
  turret_vision_cap: number;
  minimap_leader_min_score: number;
  cross_ring_drone_speed_step?: number;
  cross_ring_drone_dps_per_tier?: number;
  lv1_spawn_max_radius?: number;
  intruder_detect_bonus?: number;
  camera_wasd_speed?: number;
  hex_size: number;
  zone_lv2_radius?: number;
  ring_margin?: number;
  base_vision_extra?: number;
  node_vision_extra?: number;
  unit_vision_radius?: number;
  trophy_sell_refund_ratio?: number;
  bot_count: number;
}

export interface PveBalanceConfig {
  hive_count: number;
  hive_hq_level: number;
  hive_target_nodes: number;
  hive_target_turrets?: number;
  hive_target_barracks: number;
  hive_target_generators: number;
  hive_energy_cap: number;
  hive_regrow_interval_sec: number;
  hive_respawn_sec: number;
  hive_aggro_range: number;
  hive_intruder_aggro_range?: number;
  hive_wave_size: number;
  hive_greedy_lv1_gen_limit?: number;
  hive_hq_trophy_reward: number;
  hive_hq_energy_reward: number;
  attractor_max_active: number;
  attractor_initial_delay_sec: number;
  attractor_spawn_interval_sec: number;
  attractor_telegraph_sec?: number;
  attractor_hp: number;
  attractor_hp_by_ring?: number[];
  attractor_radius: number;
  attractor_trophy_reward: number;
  attractor_trophy_by_ring?: number[];
  attractor_energy_reward: number;
  attractor_energy_by_ring?: number[];
  attractor_score_by_ring?: number[];
}

export interface BalanceConfig {
  world: WorldBalanceConfig;
  buildings: Record<string, BuildingConfig>;
  units?: Record<string, UnitConfig>;
  pve?: PveBalanceConfig;
}

export const DEFAULT_BALANCE: BalanceConfig = balanceJson as BalanceConfig;

export function getBuildingConfigByKind(
  balance: BalanceConfig,
  kindId: number,
): BuildingConfig | undefined {
  return Object.values(balance.buildings).find((b) => b.kind_id === kindId);
}

export function getUnitConfigByKind(
  balance: BalanceConfig,
  kindId: number,
): UnitConfig | undefined {
  const units = balance.units ?? DEFAULT_BALANCE.units;
  return units ? Object.values(units).find((u) => u.kind_id === kindId) : undefined;
}

export function getBuildingRadius(balance: BalanceConfig, kindId: number): number {
  const cfg = getBuildingConfigByKind(balance, kindId);
  if (cfg) return cfg.radius;
  const fallback = getBuildingConfigByKind(DEFAULT_BALANCE, kindId);
  return fallback ? fallback.radius : 20;
}

export function getNodeHexRadius(balance: BalanceConfig): number {
  const cfg = getBuildingConfigByKind(balance, 5);
  return cfg?.effects?.node_hex_radius ?? DEFAULT_BALANCE.buildings.beacon.effects?.node_hex_radius ?? 1;
}

export function getNodeTrophyCost(balance: BalanceConfig, existingNodes: number): number {
  const cfg = getBuildingConfigByKind(balance, 5) ?? DEFAULT_BALANCE.buildings.beacon;
  const base = cfg.levels[0]?.trophy_cost ?? 0;
  const mult = cfg.effects?.node_cost_mult ?? 1.45;
  return Math.round(base * Math.pow(mult, existingNodes));
}

export function getEngineTrophyCost(balance: BalanceConfig, existingEngines: number): number {
  const cfg = getBuildingConfigByKind(balance, 6) ?? DEFAULT_BALANCE.buildings.engine;
  const base = cfg.levels[0]?.trophy_cost ?? 0;
  const mult = cfg.effects?.engine_cost_mult ?? 1.45;
  return Math.round(base * Math.pow(mult, existingEngines));
}

export async function loadBalanceConfig(): Promise<BalanceConfig> {
  try {
    const res = await fetch("/api/config");
    if (!res.ok) return DEFAULT_BALANCE;
    const raw = (await res.json()) as Partial<BalanceConfig>;
    return {
      world: { ...DEFAULT_BALANCE.world, ...(raw.world ?? {}) },
      buildings: { ...DEFAULT_BALANCE.buildings, ...(raw.buildings ?? {}) },
      units: { ...(DEFAULT_BALANCE.units ?? {}), ...(raw.units ?? {}) },
      pve: { ...DEFAULT_BALANCE.pve!, ...(raw.pve ?? {}) },
    };
  } catch {
    return DEFAULT_BALANCE;
  }
}
