use crate::metrics::{BotProfileId, NUM_BOT_PROFILES};

use super::super::World;

#[derive(Debug, Clone, Copy)]
#[allow(dead_code)]
pub(super) struct BotProfile {
    pub id: BotProfileId,
    /// Target fraction of combat hex slots allocated to turrets (0.0 = SwarmSiege, 1.0 = TurretDropper).
    pub turret_share: f32,
    /// Target fraction of combat hex slots allocated to barracks.
    pub barrack_share: f32,
    pub target_gens_per_hq: usize,
    pub desired_nodes: usize,
    pub target_engines_lv12: usize,
    pub target_engines_lv3: usize,
    /// Utility weights (0.0 .. 2.0)
    pub w_eco: f32,
    pub w_attack: f32,
    pub w_beacon: f32,
    pub w_hive: f32,
    pub w_base_drop: f32,
    pub w_escape_tp: f32,
    pub w_repair: f32,
    pub w_recall: f32,
    pub w_scout: f32,
    /// Behavioral tuning
    pub wave_min: usize,
    pub wave_cap_pct: usize,
    pub min_win_ratio: f32,
    pub uses_reinforce: bool,
    pub prefer_border_camp: bool,
    pub prefer_opportunist: bool,
    pub prefer_node_snipe: bool,
    pub scout_barrack_only: bool,
    pub reserve_turret_sec: f32,
}

pub(super) fn bot_profile(arch: u8) -> BotProfile {
    match BotProfileId::from_u8(arch) {
        // 0: TurretDropper (Пушечник) — 1 scout barrack Lv1 (Raiders) + generators + turrets, aggressive base-drops
        BotProfileId::TurretDropper => BotProfile {
            id: BotProfileId::TurretDropper,
            turret_share: 1.0,
            barrack_share: 0.0,
            target_gens_per_hq: 6,
            desired_nodes: 2,
            target_engines_lv12: 1,
            target_engines_lv3: 2,
            w_eco: 1.1,
            w_attack: 0.2,
            w_beacon: 1.15,
            w_hive: 0.1,
            w_base_drop: 1.65,
            w_escape_tp: 1.15,
            w_repair: 0.95,
            w_recall: 0.0,
            w_scout: 1.15,
            wave_min: 99,
            wave_cap_pct: 100,
            min_win_ratio: 1.1,
            uses_reinforce: false,
            prefer_border_camp: false,
            prefer_opportunist: false,
            prefer_node_snipe: false,
            scout_barrack_only: true,
            reserve_turret_sec: 7.0,
        },
        // 1: SwarmSiege (Кукловод) — 0 turrets, pure barracks + gens, Titans+Archers + reinforce + recall
        BotProfileId::SwarmSiege => BotProfile {
            id: BotProfileId::SwarmSiege,
            turret_share: 0.0,
            barrack_share: 1.0,
            target_gens_per_hq: 6,
            desired_nodes: 2,
            target_engines_lv12: 0,
            target_engines_lv3: 0,
            w_eco: 1.05,
            w_attack: 1.35,
            w_beacon: 1.75,
            w_hive: 1.25,
            w_base_drop: 0.0,
            w_escape_tp: 1.2,
            w_repair: 0.45,
            w_recall: 1.6,
            w_scout: 1.0,
            wave_min: 5,
            wave_cap_pct: 55,
            min_win_ratio: 0.72,
            uses_reinforce: true,
            prefer_border_camp: false,
            prefer_opportunist: false,
            prefer_node_snipe: false,
            scout_barrack_only: false,
            reserve_turret_sec: 0.0,
        },
        // 2: TempoHybrid (Универсал) — 38% turrets / 62% barracks, balanced tempo & scouting
        BotProfileId::TempoHybrid => BotProfile {
            id: BotProfileId::TempoHybrid,
            turret_share: 0.38,
            barrack_share: 0.62,
            target_gens_per_hq: 5,
            desired_nodes: 3,
            target_engines_lv12: 1,
            target_engines_lv3: 2,
            w_eco: 1.12,
            w_attack: 1.15,
            w_beacon: 1.65,
            w_hive: 1.1,
            w_base_drop: 0.85,
            w_escape_tp: 1.25,
            w_repair: 0.75,
            w_recall: 0.9,
            w_scout: 1.1,
            wave_min: 5,
            wave_cap_pct: 60,
            min_win_ratio: 0.82,
            uses_reinforce: true,
            prefer_border_camp: false,
            prefer_opportunist: false,
            prefer_node_snipe: false,
            scout_barrack_only: false,
            reserve_turret_sec: 4.5,
        },
        // 3: BorderBully (Пограничник) — hugs inner ring edge, pokes lower ring with turrets & drones
        BotProfileId::BorderBully => BotProfile {
            id: BotProfileId::BorderBully,
            turret_share: 0.55,
            barrack_share: 0.45,
            target_gens_per_hq: 5,
            desired_nodes: 1,
            target_engines_lv12: 1,
            target_engines_lv3: 1,
            w_eco: 1.0,
            w_attack: 1.35,
            w_beacon: 1.3,
            w_hive: 0.8,
            w_base_drop: 1.2,
            w_escape_tp: 1.0,
            w_repair: 0.7,
            w_recall: 0.75,
            w_scout: 1.05,
            wave_min: 4,
            wave_cap_pct: 50,
            min_win_ratio: 0.70,
            uses_reinforce: true,
            prefer_border_camp: true,
            prefer_opportunist: false,
            prefer_node_snipe: false,
            scout_barrack_only: false,
            reserve_turret_sec: 5.0,
        },
        // 4: Opportunist (Шакал) — avoids fair 1v1, hunts Beacons, red fog, and wounded winners
        BotProfileId::Opportunist => BotProfile {
            id: BotProfileId::Opportunist,
            turret_share: 0.30,
            barrack_share: 0.70,
            target_gens_per_hq: 5,
            desired_nodes: 2,
            target_engines_lv12: 1,
            target_engines_lv3: 1,
            w_eco: 1.0,
            w_attack: 1.15,
            w_beacon: 2.0,
            w_hive: 1.0,
            w_base_drop: 0.95,
            w_escape_tp: 1.35,
            w_repair: 0.6,
            w_recall: 1.0,
            w_scout: 1.35,
            wave_min: 4,
            wave_cap_pct: 50,
            min_win_ratio: 0.95,
            uses_reinforce: true,
            prefer_border_camp: false,
            prefer_opportunist: true,
            prefer_node_snipe: false,
            scout_barrack_only: false,
            reserve_turret_sec: 4.0,
        },
        // 5: NodeSniper (BFS-хирург) — Raider-heavy surgical strikes on Generators & Nodes
        BotProfileId::NodeSniper => BotProfile {
            id: BotProfileId::NodeSniper,
            turret_share: 0.25,
            barrack_share: 0.75,
            target_gens_per_hq: 5,
            desired_nodes: 2,
            target_engines_lv12: 0,
            target_engines_lv3: 0,
            w_eco: 1.0,
            w_attack: 1.3,
            w_beacon: 1.5,
            w_hive: 1.15,
            w_base_drop: 0.45,
            w_escape_tp: 1.05,
            w_repair: 0.55,
            w_recall: 0.95,
            w_scout: 1.2,
            wave_min: 4,
            wave_cap_pct: 48,
            min_win_ratio: 0.68,
            uses_reinforce: true,
            prefer_border_camp: false,
            prefer_opportunist: false,
            prefer_node_snipe: true,
            scout_barrack_only: false,
            reserve_turret_sec: 3.5,
        },
        // 6: GreedyTurtle (Черепаха) — max gens + turrets + aggressive point repair, tests stall/kiting
        BotProfileId::GreedyTurtle => BotProfile {
            id: BotProfileId::GreedyTurtle,
            turret_share: 0.78,
            barrack_share: 0.22,
            target_gens_per_hq: 8,
            desired_nodes: 3,
            target_engines_lv12: 0,
            target_engines_lv3: 0,
            w_eco: 1.35,
            w_attack: 0.65,
            w_beacon: 1.0,
            w_hive: 0.6,
            w_base_drop: 0.5,
            w_escape_tp: 1.4,
            w_repair: 1.7,
            w_recall: 1.1,
            w_scout: 0.6,
            wave_min: 7,
            wave_cap_pct: 80,
            min_win_ratio: 1.15,
            uses_reinforce: false,
            prefer_border_camp: false,
            prefer_opportunist: false,
            prefer_node_snipe: false,
            scout_barrack_only: false,
            reserve_turret_sec: 8.0,
        },
    }
}

/// Online server initial seeding (15 bots across Ring 1 / Ring 2 / Ring 3 covering all 7 profiles).
const ONLINE_ROSTER: [(u8, u8); 15] = [
    (1, 0),
    (1, 1),
    (1, 2),
    (1, 4),
    (1, 5),
    (2, 0),
    (2, 1),
    (2, 2),
    (2, 3),
    (2, 6),
    (3, 0),
    (3, 1),
    (3, 2),
    (3, 3),
    (3, 6),
];

impl World {
    pub(super) fn bot_maintain_roster(&mut self) {
        let target_bot_count = self.config.world.bot_count;
        if target_bot_count == 0 {
            return;
        }
        let cur_bots: Vec<(u8, u8)> = self
            .players
            .values()
            .filter(|p| p.is_bot && !p.is_hive)
            .map(|p| (p.bot_tier, p.bot_archetype))
            .collect();

        if self.sim_fair_respawn {
            // Headless simulation: all bots spawn/respawn fairly at HQ Lv1 in Ring 1 (r <= 1350 px)
            // with balanced representation across all 7 BotProfiles.
            let mut counts = [0_usize; NUM_BOT_PROFILES];
            for &(_, arch) in &cur_bots {
                counts[usize::from(arch).min(NUM_BOT_PROFILES - 1)] += 1;
            }
            let missing = target_bot_count.saturating_sub(cur_bots.len());
            for _ in 0..missing {
                let mut best_arch = 0_usize;
                let mut best_cnt = usize::MAX;
                for (a, &c) in counts.iter().enumerate() {
                    if c < best_cnt {
                        best_cnt = c;
                        best_arch = a;
                    }
                }
                counts[best_arch] += 1;
                let pid_hint = self.next_player_id;
                let prof = BotProfileId::from_u8(best_arch as u8);
                self.add_player_internal(
                    format!("{}-{pid_hint}", prof.short_ru()),
                    None,
                    0,
                    1,
                    best_arch as u8,
                );
                if self.metrics_enabled {
                    self.metrics.profile_spawns[best_arch] += 1;
                }
            }
            return;
        }

        // Online mode: keep initial Ring 1/2/3 seeding so arena is lively on startup
        if cur_bots.len() < target_bot_count {
            let mut counts_by_slot: Vec<(u8, u8)> = cur_bots;
            let mut idx = 0_usize;
            while counts_by_slot.len() < target_bot_count {
                let (tier, arch) = ONLINE_ROSTER[idx % ONLINE_ROSTER.len()];
                idx += 1;
                let already = counts_by_slot
                    .iter()
                    .filter(|&&(t, a)| t == tier && a == arch)
                    .count();
                if already == 0 || idx >= ONLINE_ROSTER.len() {
                    let num = self.next_player_id;
                    let prof = BotProfileId::from_u8(arch);
                    self.add_player_internal(format!("{}-{num}", prof.short_ru()), None, 0, tier, arch);
                    counts_by_slot.push((tier, arch));
                }
            }
        }
    }
}
