use std::collections::HashMap;

pub type PlayerId = u32;
pub type EntityId = u32;

#[derive(Debug, Clone, Copy)]
pub struct SquadOrder {
    pub target_x: f32,
    pub target_y: f32,
    pub focus_building_id: EntityId,
    /// Optional strict owner lock (used by Hive punitive squads so they never re-aggro on peaceful players).
    pub target_owner_id: PlayerId,
}

#[derive(Debug, Clone, Copy)]
pub struct PendingTeleport {
    pub target_x: f32,
    pub target_y: f32,
    pub remaining_sec: f32,
    pub total_sec: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct PendingAttractor {
    pub id: EntityId,
    pub x: f32,
    pub y: f32,
    pub ring: u8,
    pub max_hp: u32,
    pub radius: f32,
    pub remaining_sec: f32,
    pub total_sec: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct EssenceOrb {
    pub id: EntityId,
    pub x: f32,
    pub y: f32,
    pub vx: f32,
    pub vy: f32,
    pub amount: f32,
    pub age: f32,
    pub ttl: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SquadMission {
    Rally,
    VacuumOrbs,
    ContestBeacon,
    SiegeBase,
    RaidHive,
    DefendHome,
    Scout,
}

#[derive(Debug, Clone, Copy)]
pub struct SquadMissionState {
    pub mission: SquadMission,
    pub target_player_id: PlayerId,
    pub target_attractor_id: EntityId,
    pub target_pos: Option<(f32, f32)>,
    pub commit_until_tick: u64,
    pub orb_sweep_until_tick: u64,
    pub defend_hold_until_tick: u64,
    pub last_cmd_tick: u64,
    pub last_cmd_target_pos: Option<(f32, f32)>,
    pub last_cmd_focus_id: Option<EntityId>,
    pub last_mission_utility: f32,
    pub prev_total_hp: u32,
    pub prev_hp_tick: u64,
    pub recent_dps_pct_per_sec: f32,
    pub watched_kill_target: Option<(u8, EntityId, f32, f32)>, // (0=beacon, 1=player_hq, id, x, y)
    /// Human-like teleport preparation phase (0=none, 1=offensive, 2=escape)
    pub pending_tp_kind: u8,
    pub pending_tp_target_id: PlayerId,
    pub pending_tp_pos: (f32, f32),
    pub pending_tp_enemy_pos: (f32, f32),
    pub pending_tp_fire_tick: u64,
    pub next_offensive_tp_tick: u64,
    pub next_escape_tp_tick: u64,
    pub next_barrack_adapt_tick: u64,
    pub focus_is_base: bool,
    pub focus_streak: u8,
}

impl Default for SquadMissionState {
    fn default() -> Self {
        Self {
            mission: SquadMission::Rally,
            target_player_id: 0,
            target_attractor_id: 0,
            target_pos: None,
            commit_until_tick: 0,
            orb_sweep_until_tick: 0,
            defend_hold_until_tick: 0,
            last_cmd_tick: 0,
            last_cmd_target_pos: None,
            last_cmd_focus_id: None,
            last_mission_utility: 0.0,
            prev_total_hp: 0,
            prev_hp_tick: 0,
            recent_dps_pct_per_sec: 0.0,
            watched_kill_target: None,
            pending_tp_kind: 0,
            pending_tp_target_id: 0,
            pending_tp_pos: (0.0, 0.0),
            pending_tp_enemy_pos: (0.0, 0.0),
            pending_tp_fire_tick: 0,
            next_offensive_tp_tick: 0,
            next_escape_tp_tick: 0,
            next_barrack_adapt_tick: 0,
            focus_is_base: true,
            focus_streak: 0,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct BotKnownTarget {
    pub x: f32,
    pub y: f32,
    pub hq_lvl: u8,
    pub hq_hp: u32,
    pub hq_max_hp: u32,
    pub gens: u16,
    pub turrets: u16,
    pub turret_power: f32,
    pub defending_unit_power: f32,
    pub trophies: f32,
    pub observed_at_sec: f32,
    pub is_full_intel: bool,
    pub is_hive: bool,
    pub shield_sec: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArmyMode {
    Defend = 0,
    Rally = 1,
}

impl ArmyMode {
    pub fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Self::Defend),
            1 => Some(Self::Rally),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct PlayerState {
    pub id: PlayerId,
    pub user_id: Option<i64>,
    pub name: String,
    pub skin_id: u16,
    pub energy: f32,
    pub trophies: f32,
    pub total_energy_earned: f32,
    pub unit_cap: u16,
    pub hq_level: u8,
    pub army_mode: ArmyMode,
    pub rally_x: f32,
    pub rally_y: f32,
    pub spawn_protection_left: f32,
    pub score: u32,
    pub kills: u32,
    pub buildings_destroyed: u32,
    pub survival_sec: f32,
    pub is_bot: bool,
    pub is_hive: bool,
    pub bot_tier: u8,
    pub bot_think_cooldown: f32,
    pub pending_teleport: Option<PendingTeleport>,
    pub spawn_counter: u32,
    pub last_damaged_sec: f32,
    pub last_attacker_id: PlayerId,
    pub bot_archetype: u8,
    pub hq_upgrade_shield: bool,
    pub bot_known_intel: HashMap<PlayerId, BotKnownTarget>,
    pub bot_mission: SquadMissionState,
    pub bot_scout_angle: f32,
    pub last_teleport_sec: f32,
    pub squads: HashMap<u8, SquadOrder>,
    pub next_squad_id: u8,
    pub base_rally: Option<SquadOrder>,
    pub reinforce_squad: Option<u8>,
    pub hq_drone_dmg_taken: u32,
    pub hq_turret_dmg_taken: u32,
    pub repair_save_deadline: f32,
    pub escape_tp_deadline: f32,
    pub escape_tp_was_lv3: bool,
    pub base_move_target: Option<(f32, f32)>,
    pub base_focus_building_id: EntityId,
    pub processed_cmd_seq: u16,
}

impl PlayerState {
    pub fn is_in_combat(&self) -> bool {
        (self.survival_sec - self.last_damaged_sec) < 6.0
    }
}

#[derive(Debug, Clone)]
pub struct Zone {
    pub player_id: PlayerId,
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    pub team_id: u8,
    pub skin_id: u16,
}

#[derive(Debug, Clone)]
pub struct Building {
    pub id: EntityId,
    pub owner_id: PlayerId,
    pub kind: u8,
    pub level: u8,
    pub meta: u8,
    pub rel_x: f32,
    pub rel_y: f32,
    pub hp: u32,
    pub max_hp: u32,
    pub angle: u8,
    pub cooldown_left: f32,
    pub invested_cost: f32,
    pub invested_trophies: f32,
    pub last_hit_by: Option<PlayerId>,
    pub last_hit_src: u8,
    pub ruin_left: f32,
    pub repair_left_sec: f32,
    pub repair_total_sec: f32,
    pub repair_hp_left: u32,
    pub repair_hp_accum: f32,
    pub reconfig_left_sec: f32,
    pub last_mode_switch_sec: f32,
    pub last_fire_target_owner: PlayerId,
    pub last_fire_elapsed: f32,
}

#[derive(Debug, Clone)]
pub struct Unit {
    pub id: EntityId,
    pub owner_id: PlayerId,
    pub kind: u8,
    pub squad: u8,
    pub x: f32,
    pub y: f32,
    pub vx: f32,
    pub vy: f32,
    pub hp: u16,
    pub max_hp: u16,
    pub attack_cooldown_left: f32,
    pub last_hit_by: Option<PlayerId>,
    pub last_hit_src: u8,
    pub regen_accum: f32,
    pub home_id: EntityId,
    pub knockback_vx: f32,
    pub knockback_vy: f32,
    pub target_id: EntityId,
    pub target_idx: usize,
    pub target_is_building: bool,
    pub is_reinforce: bool,
    pub last_attack_target_owner: PlayerId,
    pub last_attack_elapsed: f32,
}

#[derive(Debug, Clone)]
pub struct Projectile {
    pub id: EntityId,
    pub owner_id: PlayerId,
    pub kind: u8,
    pub src_tag: u8,
    pub x: f32,
    pub y: f32,
    pub vx: f32,
    pub vy: f32,
    pub target_x: f32,
    pub target_y: f32,
    pub target_id: EntityId,
    pub target_idx: usize,
    pub target_is_building: bool,
    pub damage: u16,
    pub ttl: f32,
    pub splash_radius: f32,
    pub splash_dmg_ratio: f32,
    pub building_dmg_mult: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct CombatHeatSpot {
    pub x: f32,
    pub y: f32,
    pub power: f32,
    pub show_at_sec: f32,
    pub until_sec: f32,
}

#[derive(Debug, Clone)]
pub struct GameOverEvent {
    pub player_id: PlayerId,
    pub user_id: Option<i64>,
    pub score: u32,
    pub survival_sec: u32,
    pub kills: u32,
    pub buildings_destroyed: u32,
    pub reason: u8,
}
