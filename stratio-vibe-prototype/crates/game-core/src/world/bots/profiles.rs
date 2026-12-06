use crate::metrics::{BotProfileId, NUM_BOT_PROFILES};
use crate::telemetry::SRC_UNKNOWN;
use crate::types::{Building, PlayerId};

use super::super::hex::hex_to_rel;
use super::super::World;

/// 10-trait personality vector (0.0..=1.0) driving both macro development vector and tactical combat.
#[derive(Debug, Clone, Copy)]
pub(super) struct BotCharacter {
    // Macro development vector
    pub expand_drive: f32,
    pub upgrade_drive: f32,
    pub greed: f32,
    pub mobility_drive: f32,
    pub tech_rush: f32,
    // Micro / tactical behavior
    pub aggression: f32,
    pub surgical_focus: f32,
    pub preservation: f32,
    pub opportunism: f32,
    pub risk_tolerance: f32,
}

impl BotCharacter {
    #[inline]
    pub fn min_win_ratio(&self) -> f32 {
        1.20 - 0.50 * self.aggression
    }

    #[inline]
    pub fn wave_cap_pct(&self) -> usize {
        (75.0 - 25.0 * self.aggression).round().clamp(45.0, 80.0) as usize
    }

    #[inline]
    pub fn eco_target_ratio(&self) -> f32 {
        0.85 + 0.65 * self.greed
    }

    #[inline]
    pub fn min_pressure_survival(&self) -> f32 {
        0.80 - 0.45 * self.risk_tolerance
    }

    #[inline]
    pub fn radiation_recall_depth(&self) -> f32 {
        80.0 + 220.0 * self.risk_tolerance
    }
}

#[derive(Debug, Clone, Copy)]
#[allow(dead_code)]
pub(super) struct BotProfile {
    pub id: BotProfileId,
    /// Target fraction of combat hex slots allocated to turrets vs barracks.
    pub turret_share: f32,
    pub barrack_share: f32,
    /// Target base cruising speed (0.0 = static fortress, >0 = builds/upgrades Engines to maintain speed).
    pub target_base_speed: f32,
    /// Base unit composition weights: [Raider, Archer, Titan] (dynamically adapted to enemy intel).
    pub base_unit_weights: [f32; 3],
    /// Mission utility weights (0.0 .. 2.0)
    pub w_attack: f32,
    pub w_beacon: f32,
    pub w_hive: f32,
    pub w_base_drop: f32,
    pub w_escape_tp: f32,
    pub w_scout: f32,
    /// Structural traits
    pub uses_reinforce: bool,
    pub prefer_border_camp: bool,
    pub prefer_node_snipe: bool,
    pub allow_lv1_greedy_gens: bool,
    pub reserve_turret_sec: f32,
    pub ch: BotCharacter,
}

pub(super) fn bot_profile(arch: u8) -> BotProfile {
    match BotProfileId::from_u8(arch) {
        // 0: TurretDropper (Пушечник) — fast compact Lv3 turret cruiser + scout/support barracks
        BotProfileId::TurretDropper => BotProfile {
            id: BotProfileId::TurretDropper,
            turret_share: 0.85,
            barrack_share: 0.15,
            target_base_speed: 140.0,
            base_unit_weights: [0.35, 0.55, 0.10],
            w_attack: 0.45,
            w_beacon: 1.35,
            w_hive: 0.45,
            w_base_drop: 1.65,
            w_escape_tp: 1.15,
            w_scout: 1.20,
            uses_reinforce: false,
            prefer_border_camp: false,
            prefer_node_snipe: false,
            allow_lv1_greedy_gens: false,
            reserve_turret_sec: 7.0,
            ch: BotCharacter {
                expand_drive: 0.35,
                upgrade_drive: 0.85,
                greed: 0.50,
                mobility_drive: 0.90,
                tech_rush: 0.70,
                aggression: 0.65,
                surgical_focus: 0.45,
                preservation: 0.60,
                opportunism: 0.55,
                risk_tolerance: 0.30,
            },
        },
        // 1: SwarmSiege (Кукловод) — wide barrack expansion, minimal defense turrets, overwhelming swarm
        BotProfileId::SwarmSiege => BotProfile {
            id: BotProfileId::SwarmSiege,
            turret_share: 0.10,
            barrack_share: 0.90,
            target_base_speed: 0.0,
            base_unit_weights: [0.15, 0.45, 0.40],
            w_attack: 1.35,
            w_beacon: 1.80,
            w_hive: 1.35,
            w_base_drop: 0.0,
            w_escape_tp: 1.15,
            w_scout: 1.0,
            uses_reinforce: true,
            prefer_border_camp: false,
            prefer_node_snipe: false,
            allow_lv1_greedy_gens: false,
            reserve_turret_sec: 1.5,
            ch: BotCharacter {
                expand_drive: 0.75,
                upgrade_drive: 0.35,
                greed: 0.45,
                mobility_drive: 0.00,
                tech_rush: 0.45,
                aggression: 0.85,
                surgical_focus: 0.20,
                preservation: 0.25,
                opportunism: 0.40,
                risk_tolerance: 0.45,
            },
        },
        // 2: TempoHybrid (Универсал) — balanced expansion, upgrades, mobility & mixed army
        BotProfileId::TempoHybrid => BotProfile {
            id: BotProfileId::TempoHybrid,
            turret_share: 0.40,
            barrack_share: 0.60,
            target_base_speed: 110.0,
            base_unit_weights: [0.15, 0.55, 0.30],
            w_attack: 1.15,
            w_beacon: 1.65,
            w_hive: 1.20,
            w_base_drop: 0.85,
            w_escape_tp: 1.20,
            w_scout: 1.1,
            uses_reinforce: true,
            prefer_border_camp: false,
            prefer_node_snipe: false,
            allow_lv1_greedy_gens: false,
            reserve_turret_sec: 4.5,
            ch: BotCharacter {
                expand_drive: 0.70,
                upgrade_drive: 0.60,
                greed: 0.60,
                mobility_drive: 0.55,
                tech_rush: 0.70,
                aggression: 0.60,
                surgical_focus: 0.50,
                preservation: 0.55,
                opportunism: 0.55,
                risk_tolerance: 0.35,
            },
        },
        // 3: BorderBully (Пограничник) — builds strong core first, hugs inner edge, raids lower rings
        BotProfileId::BorderBully => BotProfile {
            id: BotProfileId::BorderBully,
            turret_share: 0.55,
            barrack_share: 0.45,
            target_base_speed: 115.0,
            base_unit_weights: [0.25, 0.45, 0.30],
            w_attack: 1.35,
            w_beacon: 1.35,
            w_hive: 0.95,
            w_base_drop: 1.20,
            w_escape_tp: 1.0,
            w_scout: 1.05,
            uses_reinforce: true,
            prefer_border_camp: true,
            prefer_node_snipe: false,
            allow_lv1_greedy_gens: false,
            reserve_turret_sec: 5.0,
            ch: BotCharacter {
                expand_drive: 0.30,
                upgrade_drive: 0.75,
                greed: 0.35,
                mobility_drive: 0.70,
                tech_rush: 0.30,
                aggression: 0.80,
                surgical_focus: 0.55,
                preservation: 0.45,
                opportunism: 0.65,
                risk_tolerance: 0.90,
            },
        },
        // 4: Opportunist (Шакал) — fast mobile predator, avoids fair 1v1, snipes wounded & Beacons
        BotProfileId::Opportunist => BotProfile {
            id: BotProfileId::Opportunist,
            turret_share: 0.30,
            barrack_share: 0.70,
            target_base_speed: 130.0,
            base_unit_weights: [0.30, 0.50, 0.20],
            w_attack: 1.15,
            w_beacon: 2.0,
            w_hive: 1.15,
            w_base_drop: 0.95,
            w_escape_tp: 1.35,
            w_scout: 1.40,
            uses_reinforce: true,
            prefer_border_camp: false,
            prefer_node_snipe: false,
            allow_lv1_greedy_gens: false,
            reserve_turret_sec: 4.0,
            ch: BotCharacter {
                expand_drive: 0.50,
                upgrade_drive: 0.70,
                greed: 0.55,
                mobility_drive: 0.80,
                tech_rush: 0.65,
                aggression: 0.35,
                surgical_focus: 0.70,
                preservation: 0.70,
                opportunism: 0.95,
                risk_tolerance: 0.40,
            },
        },
        // 5: NodeSniper (BFS-хирург) — surgical strikes on Nodes & Generators
        BotProfileId::NodeSniper => BotProfile {
            id: BotProfileId::NodeSniper,
            turret_share: 0.25,
            barrack_share: 0.75,
            target_base_speed: 85.0,
            base_unit_weights: [0.50, 0.35, 0.15],
            w_attack: 1.30,
            w_beacon: 1.55,
            w_hive: 1.15,
            w_base_drop: 0.0,
            w_escape_tp: 1.05,
            w_scout: 1.2,
            uses_reinforce: true,
            prefer_border_camp: false,
            prefer_node_snipe: true,
            allow_lv1_greedy_gens: false,
            reserve_turret_sec: 3.5,
            ch: BotCharacter {
                expand_drive: 0.60,
                upgrade_drive: 0.40,
                greed: 0.40,
                mobility_drive: 0.40,
                tech_rush: 0.35,
                aggression: 0.75,
                surgical_focus: 0.90,
                preservation: 0.35,
                opportunism: 0.60,
                risk_tolerance: 0.50,
            },
        },
        // 6: GreedyTurtle (Черепаха) — aggressive Ring 3 rush, unbounded expansion & heavy repair
        BotProfileId::GreedyTurtle => BotProfile {
            id: BotProfileId::GreedyTurtle,
            turret_share: 0.70,
            barrack_share: 0.30,
            target_base_speed: 0.0,
            base_unit_weights: [0.10, 0.50, 0.40],
            w_attack: 0.75,
            w_beacon: 1.15,
            w_hive: 0.75,
            w_base_drop: 0.0,
            w_escape_tp: 1.40,
            w_scout: 0.65,
            uses_reinforce: false,
            prefer_border_camp: false,
            prefer_node_snipe: false,
            allow_lv1_greedy_gens: true,
            reserve_turret_sec: 8.0,
            ch: BotCharacter {
                expand_drive: 0.95,
                upgrade_drive: 0.55,
                greed: 0.95,
                mobility_drive: 0.00,
                tech_rush: 0.90,
                aggression: 0.25,
                surgical_focus: 0.30,
                preservation: 0.95,
                opportunism: 0.30,
                risk_tolerance: 0.15,
            },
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
