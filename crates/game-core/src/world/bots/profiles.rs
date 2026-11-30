use crate::metrics::{BotProfileId, NUM_BOT_PROFILES};
use crate::telemetry::SRC_UNKNOWN;
use crate::types::{Building, PlayerId};

use super::super::hex::hex_to_rel;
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
    pub w_orbs: f32,
    /// Behavioral tuning
    pub wave_min: usize,
    pub wave_cap_pct: usize,
    pub min_win_ratio: f32,
    pub uses_reinforce: bool,
    pub prefer_border_camp: bool,
    pub prefer_opportunist: bool,
    pub prefer_node_snipe: bool,
    pub scout_barrack_only: bool,
    /// If true (GreedyTurtle / TurretDropper), may build 4th+ generator on Lv1 ONLY after >= 3 turrets are up.
    pub allow_lv1_greedy_gens: bool,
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
            w_beacon: 1.35,
            w_hive: 0.45,
            w_base_drop: 1.65,
            w_escape_tp: 1.15,
            w_repair: 0.95,
            w_recall: 0.0,
            w_scout: 1.15,
            w_orbs: 1.35,
            wave_min: 2,
            wave_cap_pct: 50,
            min_win_ratio: 1.1,
            uses_reinforce: false,
            prefer_border_camp: false,
            prefer_opportunist: false,
            prefer_node_snipe: false,
            scout_barrack_only: true,
            allow_lv1_greedy_gens: false,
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
            w_beacon: 1.85,
            w_hive: 1.35,
            w_base_drop: 0.0,
            w_escape_tp: 1.2,
            w_repair: 0.45,
            w_recall: 1.6,
            w_scout: 1.0,
            w_orbs: 1.35,
            wave_min: 5,
            wave_cap_pct: 65,
            min_win_ratio: 0.72,
            uses_reinforce: true,
            prefer_border_camp: false,
            prefer_opportunist: false,
            prefer_node_snipe: false,
            scout_barrack_only: false,
            allow_lv1_greedy_gens: false,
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
            w_beacon: 1.70,
            w_hive: 1.20,
            w_base_drop: 0.85,
            w_escape_tp: 1.25,
            w_repair: 0.75,
            w_recall: 0.9,
            w_scout: 1.1,
            w_orbs: 1.30,
            wave_min: 5,
            wave_cap_pct: 65,
            min_win_ratio: 0.82,
            uses_reinforce: true,
            prefer_border_camp: false,
            prefer_opportunist: false,
            prefer_node_snipe: false,
            scout_barrack_only: false,
            allow_lv1_greedy_gens: false,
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
            w_beacon: 1.35,
            w_hive: 0.95,
            w_base_drop: 1.2,
            w_escape_tp: 1.0,
            w_repair: 0.7,
            w_recall: 0.75,
            w_scout: 1.05,
            w_orbs: 1.40,
            wave_min: 4,
            wave_cap_pct: 60,
            min_win_ratio: 0.72,
            uses_reinforce: true,
            prefer_border_camp: true,
            prefer_opportunist: false,
            prefer_node_snipe: false,
            scout_barrack_only: false,
            allow_lv1_greedy_gens: false,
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
            w_hive: 1.15,
            w_base_drop: 0.95,
            w_escape_tp: 1.35,
            w_repair: 0.6,
            w_recall: 1.0,
            w_scout: 1.35,
            w_orbs: 1.95,
            wave_min: 4,
            wave_cap_pct: 60,
            min_win_ratio: 0.95,
            uses_reinforce: true,
            prefer_border_camp: false,
            prefer_opportunist: true,
            prefer_node_snipe: false,
            scout_barrack_only: false,
            allow_lv1_greedy_gens: false,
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
            w_beacon: 1.55,
            w_hive: 1.15,
            w_base_drop: 0.0,
            w_escape_tp: 1.05,
            w_repair: 0.55,
            w_recall: 0.95,
            w_scout: 1.2,
            w_orbs: 1.50,
            wave_min: 4,
            wave_cap_pct: 60,
            min_win_ratio: 0.70,
            uses_reinforce: true,
            prefer_border_camp: false,
            prefer_opportunist: false,
            prefer_node_snipe: true,
            scout_barrack_only: false,
            allow_lv1_greedy_gens: false,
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
            w_beacon: 1.05,
            w_hive: 0.75,
            w_base_drop: 0.0,
            w_escape_tp: 1.4,
            w_repair: 1.6,
            w_recall: 1.1,
            w_scout: 0.6,
            w_orbs: 1.20,
            wave_min: 6,
            wave_cap_pct: 70,
            min_win_ratio: 1.15,
            uses_reinforce: false,
            prefer_border_camp: false,
            prefer_opportunist: false,
            prefer_node_snipe: false,
            scout_barrack_only: false,
            allow_lv1_greedy_gens: true,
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

        // One-time startup seeding in online mode: place bots across Rings 1/2/3 already upgraded for their ring.
        // Any subsequent respawns after a bot dies happen fairly in Ring 1 at HQ Lv1 (same as regular players).
        if !self.sim_fair_respawn && !self.initial_bots_seeded {
            self.initial_bots_seeded = true;
            let mut spawned = cur_bots.len();
            let mut idx = 0_usize;
            while spawned < target_bot_count {
                let (tier, arch) = ONLINE_ROSTER[idx % ONLINE_ROSTER.len()];
                idx += 1;
                let num = self.next_player_id;
                let prof = BotProfileId::from_u8(arch);
                let pid = self.add_player_internal(
                    format!("{}-{num}", prof.short_ru()),
                    None,
                    0,
                    tier,
                    arch,
                );
                if tier >= 2 {
                    self.seed_initial_tiered_bot_base(pid, tier);
                }
                if self.metrics_enabled {
                    self.metrics.profile_spawns[usize::from(arch).min(NUM_BOT_PROFILES - 1)] += 1;
                }
                spawned += 1;
            }
            return;
        }

        // All respawns (and fair-sim spawns): spawn in center Ring 1 at HQ Lv1 on equal terms with players.
        let missing = target_bot_count.saturating_sub(cur_bots.len());
        if missing == 0 {
            return;
        }
        let mut counts = [0_usize; NUM_BOT_PROFILES];
        for &(_, arch) in &cur_bots {
            counts[usize::from(arch).min(NUM_BOT_PROFILES - 1)] += 1;
        }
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
    }

    /// Pre-builds an appropriate base for initial Ring 2 / Ring 3 startup bots so they are immediately viable.
    fn seed_initial_tiered_bot_base(&mut self, pid: PlayerId, tier: u8) {
        let lvl = tier.clamp(2, 3);
        let (gens, barracks, turrets, engines, start_energy) = if lvl >= 3 {
            (6_usize, 2_usize, 3_usize, 1_usize, 420.0_f32)
        } else {
            (4_usize, 1_usize, 2_usize, 0_usize, 260.0_f32)
        };

        // Turrets on outer perimeter
        for _ in 0..turrets {
            self.seed_bot_module(pid, 2, lvl, 0, true);
        }
        // Engines in inner protected ring
        for _ in 0..engines {
            self.seed_bot_module(pid, 6, (lvl - 1).max(1), 0, false);
        }
        // Barracks (mix Raiders & Archers at Lv2+)
        for i in 0..barracks {
            let meta = if lvl >= 2 && i % 2 == 1 { 1_u8 << 2 } else { 0_u8 };
            self.seed_bot_module(pid, 3, lvl, meta, false);
        }
        // Generators packed in inner rhombuses
        for _ in 0..gens {
            self.seed_bot_module(pid, 1, lvl, 0, false);
        }

        if let Some(p) = self.players.get_mut(&pid) {
            p.energy = p.energy.max(start_energy);
        }
        self.recompute_unit_cap(pid);
    }

    fn seed_bot_module(
        &mut self,
        pid: PlayerId,
        kind: u8,
        level: u8,
        meta: u8,
        prefer_outer: bool,
    ) {
        let _ = self.ensure_base_grid(pid);
        let pos = if kind == 1 {
            self.base_grid_cache.get(&pid).and_then(|c| {
                c.free_rhombuses
                    .iter()
                    .min_by(|a, b| {
                        let da = a.1 .0 * a.1 .0 + a.1 .1 * a.1 .1;
                        let db = b.1 .0 * b.1 .0 + b.1 .1 * b.1 .1;
                        da.total_cmp(&db)
                    })
                    .map(|x| x.1)
            })
        } else {
            let existing_same: Vec<(f32, f32)> = self
                .buildings
                .iter()
                .filter(|b| b.owner_id == pid && b.kind == kind && b.hp > 0)
                .map(|b| (b.rel_x, b.rel_y))
                .collect();
            let hex_size = self.config.world.hex_size;
            self.base_grid_cache.get(&pid).and_then(|c| {
                c.free_hexes
                    .iter()
                    .copied()
                    .max_by(|a, b| {
                        let score_of = |(q, r): (i32, i32)| {
                            let (cx, cy) = hex_to_rel(q, r, hex_size);
                            let dist_hq = cx.hypot(cy);
                            if prefer_outer {
                                let min_d = existing_same
                                    .iter()
                                    .map(|&(tx, ty)| (cx - tx).hypot(cy - ty))
                                    .fold(200.0_f32, f32::min);
                                dist_hq + min_d * 0.7
                            } else {
                                -dist_hq
                            }
                        };
                        score_of(*a).total_cmp(&score_of(*b))
                    })
                    .map(|(q, r)| hex_to_rel(q, r, hex_size))
            })
        };
        let Some((rel_x, rel_y)) = pos else {
            return;
        };
        let lvl_idx = usize::from(level.saturating_sub(1));
        let (hp, inv_cost, inv_trophies) = self
            .config
            .building_by_kind(kind)
            .map(|c| {
                let hp = c
                    .levels
                    .get(lvl_idx)
                    .or_else(|| c.levels.first())
                    .map(|l| l.hp)
                    .unwrap_or(200);
                let mut ec = 0.0_f32;
                let mut tc = 0.0_f32;
                for l in c.levels.iter().take(lvl_idx + 1) {
                    ec += l.cost;
                    tc += l.trophy_cost;
                }
                (hp, ec, tc)
            })
            .unwrap_or((200, 0.0, 0.0));

        let id = self.alloc_entity_id();
        self.buildings.push(Building {
            id,
            owner_id: pid,
            kind,
            level,
            meta,
            rel_x,
            rel_y,
            hp,
            max_hp: hp,
            angle: 0,
            cooldown_left: 0.0,
            invested_cost: inv_cost,
            invested_trophies: inv_trophies,
            last_hit_by: None,
            last_hit_src: SRC_UNKNOWN,
            ruin_left: 0.0,
            repair_left_sec: 0.0,
            repair_total_sec: 0.0,
            repair_hp_left: 0,
            repair_hp_accum: 0.0,
            reconfig_left_sec: 0.0,
            last_mode_switch_sec: -100.0,
            last_fire_target_owner: 0,
            last_fire_elapsed: -100.0,
        });
        self.invalidate_base_grid(pid);
    }
}
