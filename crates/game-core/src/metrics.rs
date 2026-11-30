use serde::{Deserialize, Serialize};

pub const NUM_BOT_PROFILES: usize = 7;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum BotProfileId {
    TurretDropper = 0,
    SwarmSiege = 1,
    TempoHybrid = 2,
    BorderBully = 3,
    Opportunist = 4,
    NodeSniper = 5,
    GreedyTurtle = 6,
}

impl BotProfileId {
    pub const ALL: [Self; NUM_BOT_PROFILES] = [
        Self::TurretDropper,
        Self::SwarmSiege,
        Self::TempoHybrid,
        Self::BorderBully,
        Self::Opportunist,
        Self::NodeSniper,
        Self::GreedyTurtle,
    ];

    #[inline]
    pub fn from_u8(v: u8) -> Self {
        match v {
            0 => Self::TurretDropper,
            1 => Self::SwarmSiege,
            2 => Self::TempoHybrid,
            3 => Self::BorderBully,
            4 => Self::Opportunist,
            5 => Self::NodeSniper,
            _ => Self::GreedyTurtle,
        }
    }

    #[inline]
    pub fn name(self) -> &'static str {
        match self {
            Self::TurretDropper => "TurretDropper",
            Self::SwarmSiege => "SwarmSiege",
            Self::TempoHybrid => "TempoHybrid",
            Self::BorderBully => "BorderBully",
            Self::Opportunist => "Opportunist",
            Self::NodeSniper => "NodeSniper",
            Self::GreedyTurtle => "GreedyTurtle",
        }
    }

    #[inline]
    pub fn short_ru(self) -> &'static str {
        match self {
            Self::TurretDropper => "Пушечник",
            Self::SwarmSiege => "Кукловод",
            Self::TempoHybrid => "Универсал",
            Self::BorderBully => "Пограничник",
            Self::Opportunist => "Шакал",
            Self::NodeSniper => "Хирург",
            Self::GreedyTurtle => "Черепаха",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SimMetrics {
    pub ticks: u64,
    pub total_sec: f64,

    // Per-profile aggregates (indexed by BotProfileId as usize)
    pub profile_top3_ticks: [u64; NUM_BOT_PROFILES],
    pub profile_alive_ticks: [u64; NUM_BOT_PROFILES],
    pub profile_combat_ticks: [u64; NUM_BOT_PROFILES],
    pub profile_deaths: [u32; NUM_BOT_PROFILES],
    pub profile_kills: [u32; NUM_BOT_PROFILES],
    pub profile_spawns: [u32; NUM_BOT_PROFILES],
    pub profile_final_scores: [Vec<u32>; NUM_BOT_PROFILES],

    // Killer x Victim HQ kill matrix (only bot-vs-bot)
    pub kill_matrix: [[u32; NUM_BOT_PROFILES]; NUM_BOT_PROFILES],

    // Pacing samples (seconds from spawn)
    pub time_to_lv2_sec: Vec<f32>,
    pub time_to_lv3_sec: Vec<f32>,
    pub time_to_hive_kill_sec: Vec<f32>,
    pub lv1_lifetimes_sec: Vec<f32>,

    // Combat density by ring (index 0=Ring1, 1=Ring2, 2=Ring3)
    pub pvp_hq_kills_by_ring: [u32; 3],
    pub pvp_unit_kills_by_ring: [u32; 3],

    // HQ death causes: [0]=pure drones, [1]=turret base-drop, [2]=combined assault
    pub hq_death_causes: [u32; 3],

    // Mechanical diagnostics
    pub turret_ready_with_target_ticks: u64,
    pub turret_starved_ticks: u64,

    pub cross_ring_kills: u32,
    pub pressure_field_drone_deaths: u32,
    /// [0]=garrison_squad0, [1]=combat_squads, [2]=reinforce_in_transit
    pub pressure_field_deaths_by_src: [u32; 3],
    /// [0]=border_bully_deaths, [1]=other_profiles_deaths
    pub pressure_field_deaths_by_profile: [u32; 2],
    pub hive_intercept_kills: u32,

    /// Cumulative alive non-hive drones per ring across ticks (divide by ticks -> avg)
    pub drones_alive_ring_ticks: [u64; 3],
    /// Cumulative live Lv3 non-hive bases and their live Nodes across ticks
    pub lv3_base_ticks: u64,
    pub lv3_nodes_sum_ticks: u64,

    pub total_modules_destroyed: u64,
    pub bfs_cascade_modules_lost: u64,

    pub repair_uses: u32,
    pub repair_energy_spent: f64,
    pub total_energy_earned_all: f64,
    pub repair_saves: u32,

    pub tp_attack_count: u32,
    pub tp_escape_count: u32,
    pub tp_escape_survived: u32,
    pub tp_escape_lv3_attempts: u32,
    pub tp_escape_lv3_survived: u32,

    /// Cumulative score earned by non-hive players: [0]=drones, [1]=modules, [2]=hq, [3]=pve
    pub score_by_source: [u64; 4],

    /// Per-profile live Engine counts and base speeds summed over alive ticks
    pub profile_engines_ticks: [u64; NUM_BOT_PROFILES],
    pub profile_base_speed_sum_ticks: [f64; NUM_BOT_PROFILES],
    /// Per-profile live Lv3-only Engine counts, base speeds, and full build breakdown
    pub profile_lv3_alive_ticks: [u64; NUM_BOT_PROFILES],
    pub profile_lv3_engines_ticks: [u64; NUM_BOT_PROFILES],
    pub profile_lv3_speed_sum_ticks: [f64; NUM_BOT_PROFILES],
    pub profile_lv3_turrets_ticks: [u64; NUM_BOT_PROFILES],
    pub profile_lv3_factories_ticks: [u64; NUM_BOT_PROFILES],
    pub profile_lv3_generators_ticks: [u64; NUM_BOT_PROFILES],
    pub profile_lv3_nodes_ticks: [u64; NUM_BOT_PROFILES],
    /// Per-profile damage dealt by source: [0]=Raider, [1]=Gunner, [2]=Titan, [3]=TurretAuto, [4]=TurretPlasma, [5]=TurretSiege
    pub profile_dmg_by_src: [[u64; 6]; NUM_BOT_PROFILES],
    /// Live Lv2-3 turret mode ticks: [0]=Autocannon, [1]=Plasma, [2]=Siege
    #[serde(default)]
    pub turret_mode_ticks: [u64; 3],
    /// Cross-ring kill breakdown: [0]=r2_to_r1, [1]=r3_to_r2, [2]=r3_to_r1
    pub cross_ring_kills_by_pair: [u32; 3],
    /// Cross-ring kill cause: [0]=drones, [1]=turrets_or_combo
    pub cross_ring_kills_by_cause: [u32; 2],
    /// Cross-ring victim position split: home ring (v_ring <= victim_hq) vs ventured out (v_ring > victim_hq)
    pub cross_ring_victim_in_home_ring: u32,
    pub cross_ring_victim_ventured_out: u32,
    /// Beacon (Attractor) contest telemetry
    pub beacons_destroyed: u32,
    pub beacon_contestants_sum: u64,
    pub beacon_ttk_sec: Vec<f32>,
    pub factories_destroyed: u32,
    pub engines_destroyed: u32,
    pub los_total_shots: u64,
    pub los_redirected_shots: u64,
    /// Bot AI behavioral telemetry (Section 6)
    #[serde(default)]
    pub bot_squad_cmd_switches: u64,
    #[serde(default)]
    pub essence_orbs_spawned_amount: f64,
    #[serde(default)]
    pub essence_orbs_collected_amount: f64,
    #[serde(default)]
    pub essence_orbs_expired_amount: f64,
    #[serde(default)]
    pub hive_punitive_triggers_unprotected: u32,
    #[serde(default)]
    pub hive_punitive_triggers_defended: u32,
    #[serde(default)]
    pub shielded_attack_attempts: u32,
}
