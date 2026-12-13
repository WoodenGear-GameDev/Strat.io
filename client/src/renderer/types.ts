/**
 * Типы DTO, возвращаемых из `stratio-wasm` через `serde-wasm-bindgen` (обычные JS-объекты без `.free()`).
 * Контракт 1-в-1 совпадает со структурами в `crates/stratio-wasm/src/views.rs`.
 */

export interface ArenaConfig {
  hex_size: number;
  ring1_radius: number;
  ring2_radius: number;
  map_radius: number;
  r_eq: number;
}

export interface BaseOverlayView {
  player_id: number;
  is_mine: boolean;
  nickname: string;
  is_leader: boolean;
  label_x: number;
  label_y: number;
  hex_centers: number[];
  occupied_flags: number[];
  perimeter_edges: number[];
  node_links: number[];
}

export interface HoverSnapView {
  rhombus: number;
  tool_code: number;
  can_place: boolean;
  center_x: number;
  center_y: number;
  range: number;
  new_hex_centers: number[];
}

export interface BuildingView {
  kind: number;
  level: number;
  is_mine: boolean;
  is_selected: boolean;
  is_ruin: boolean;
  center_x: number;
  center_y: number;
  rhombus: number;
  hp_ratio: number;
  turret_mode: number;
  turret_angle: number;
  barracks_paused: boolean;
  barracks_drone: number;
  repair_progress: number;
  ruin_ratio: number;
  hit_flash: number;
  shake_x: number;
  shake_y: number;
  hq_upgrade_ready: boolean;
}

export interface DroneView {
  id: number;
  x: number;
  y: number;
  heading: number;
  kind: number;
  hp_ratio: number;
  is_mine: boolean;
  overheat: number;
}

export interface ShieldView {
  x: number;
  y: number;
  radius: number;
  is_mine: boolean;
  is_upgrade: boolean;
  ratio: number;
}

export interface TeleportView {
  from_x: number;
  from_y: number;
  to_x: number;
  to_y: number;
  progress: number;
  valid: boolean;
  zone_radius: number;
}

export interface HitscanShotView {
  from_x: number;
  from_y: number;
  to_x: number;
  to_y: number;
  weapon_type: number;
  owner_color: number;
}

export interface MeleeHitView {
  drone_id: number;
  dir_u8: number;
}

export interface FrameView {
  anim_time: number;
  grid_mode: number;
  camera: { offset_x: number; offset_y: number; zoom: number };
  hover?: HoverSnapView | null;
  base_overlays: BaseOverlayView[];
  buildings: BuildingView[];
  drones: DroneView[];
  shields: ShieldView[];
  teleport?: TeleportView | null;
  hitscan_shots: HitscanShotView[];
  melee_hits: MeleeHitView[];
}

export interface MinimapView {
  base_x: number;
  base_y: number;
  cam_x: number;
  cam_y: number;
  target?: [number, number] | null;
  top_leaders: Array<{ x: number; y: number; color_id: number }>;
  intruder_pings: Array<{ x: number; y: number }>;
  red_fog: Array<{ x: number; y: number }>;
}

export interface ToolCostView {
  energy: number;
  essence: number;
  can_afford: boolean;
}

export interface BarracksCardView {
  paused: boolean;
  drone_kind: number;
  level: number;
}

export interface TurretCardView {
  mode: number;
  level: number;
}

export interface SelectedCardView {
  title: string;
  level: number;
  hp: number;
  max_hp: number;
  hp_ratio: number;
  has_upgrade: boolean;
  can_upgrade: boolean;
  upgrade_energy: number;
  upgrade_essence: number;
  can_repair: boolean;
  is_repairing: boolean;
  can_sell: boolean;
  sell_energy: number;
  sell_essence: number;
  barracks?: BarracksCardView | null;
  turret?: TurretCardView | null;
}

export interface UiState {
  context_is_drones: boolean;
  drones_enabled: boolean;
  auto_reinforce: boolean;
  recall_enabled: boolean;
  active_tool_code: number;
  teleport_aim: boolean;
  teleport_cost: number;
  teleport_confirm_cost?: number | null;
  under_attack: boolean;
  score: number;
  energy: number;
  energy_cap: number;
  energy_rate: number;
  essence: number;
  supply_used: number;
  supply_cap: number;
  squad_count: number;
  garrison_count: number;
  hq_level: number;
  hq_has_upgrade: boolean;
  hq_can_upgrade: boolean;
  hq_upgrade_energy: number;
  hq_upgrade_essence: number;
  build_costs: ToolCostView[];
  selected_card?: SelectedCardView | null;
  toast_text?: string | null;
  rtt_ms: number;
  fps: number;
  server_tps: number;
  server_tick: number;
  entities_count: number;
  leaderboard_text: string;
  game_over_text?: string | null;
}
