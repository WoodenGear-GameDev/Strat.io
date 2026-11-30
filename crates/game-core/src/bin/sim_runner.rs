use std::env;
use std::fs;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use game_core::config::BalanceConfig;
use game_core::metrics::{BotProfileId, SimMetrics, NUM_BOT_PROFILES};
use game_core::world::World;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ProfileSummary {
    profile: String,
    ru: String,
    #[serde(default)]
    bot_slots: usize,
    top3_share_pct: f64,
    #[serde(default)]
    top3_per_slot_pct: f64,
    combat_uptime_pct: f64,
    median_score: u32,
    kills: u32,
    deaths: u32,
    #[serde(default)]
    lives_count: u32,
    kd: f64,
    #[serde(default)]
    avg_engines_per_base: f64,
    #[serde(default)]
    avg_base_speed: f64,
    #[serde(default)]
    avg_lv3_engines: f64,
    #[serde(default)]
    avg_lv3_speed: f64,
    /// [Tur, Fab, GenHex, Eng, Node] average live counts at HQ Lv3
    #[serde(default)]
    avg_lv3_build: [f64; 5],
    /// [Raider, Gunner, Titan, TurretAuto, TurretPlasma, TurretSiege] damage share (%)
    #[serde(default)]
    dmg_share_pct: [f64; 6],
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct AggregatedReport {
    balance_path: String,
    seeds: usize,
    minutes: f32,
    bots: usize,
    wall_sec: f64,
    profiles: Vec<ProfileSummary>,
    kill_matrix: [[u32; NUM_BOT_PROFILES]; NUM_BOT_PROFILES],
    pacing_lv2_med_sec: f32,
    pacing_lv2_p90_sec: f32,
    pacing_lv3_med_sec: f32,
    pacing_lv3_p90_sec: f32,
    pacing_hive_med_sec: f32,
    lv1_lifetime_med_sec: f32,
    pvp_hq_kills_per_min_ring: [f64; 3],
    pvp_unit_kills_per_min_ring: [f64; 3],
    hq_death_causes_pct: [f64; 3],
    turret_starvation_pct: f64,
    cross_ring_kills: u32,
    #[serde(default)]
    cross_ring_kills_by_pair: [u32; 3],
    #[serde(default)]
    cross_ring_kills_by_cause: [u32; 2],
    #[serde(default)]
    cross_ring_victim_in_home_ring: u32,
    #[serde(default)]
    cross_ring_victim_ventured_out: u32,
    #[serde(default)]
    beacons_destroyed: u32,
    #[serde(default)]
    beacon_contestants_avg: f64,
    #[serde(default)]
    beacon_ttk_med_sec: f32,
    /// Global damage share (%) across all bots: [Raider, Gunner, Titan, TurretAuto, TurretPlasma, TurretSiege]
    #[serde(default)]
    dmg_share_pct: [f64; 6],
    /// Live Lv2-3 turret mode share (%): [Autocannon, Plasma, Siege]
    #[serde(default)]
    turret_mode_share_pct: [f64; 3],
    pressure_field_drone_deaths: u32,
    #[serde(default)]
    pressure_field_deaths_by_src: [u32; 3],
    #[serde(default)]
    pressure_field_deaths_by_profile: [u32; 2],
    hive_intercept_kills: u32,
    #[serde(default)]
    avg_drones_alive_ring: [f64; 3],
    #[serde(default)]
    avg_nodes_per_lv3_base: f64,
    bfs_cascade_loss_pct: f64,
    repair_uses: u32,
    repair_save_rate_pct: f64,
    repair_energy_share_pct: f64,
    tp_attack_count: u32,
    tp_escape_count: u32,
    escape_tp_success_pct: f64,
    escape_tp_lv3_success_pct: f64,
    #[serde(default)]
    score_share_by_source_pct: [f64; 4],
    #[serde(default)]
    factories_destroyed_per_min: f64,
    #[serde(default)]
    engines_destroyed_per_min: f64,
    #[serde(default)]
    los_redirected_shots_pct: f64,
    #[serde(default)]
    squad_cmd_switches_per_min: f64,
    #[serde(default)]
    essence_orbs_collected_pct: f64,
    #[serde(default)]
    essence_orbs_expired_pct: f64,
    #[serde(default)]
    hive_punitive_triggers_unprotected: u32,
    #[serde(default)]
    hive_punitive_triggers_defended: u32,
    #[serde(default)]
    shielded_attack_attempts: u32,
    #[serde(default)]
    lv1_to_lv2_conversion_pct: f64,
}

fn profile_bot_slots(bots: usize, idx: usize) -> usize {
    let base = bots / NUM_BOT_PROFILES;
    let rem = bots % NUM_BOT_PROFILES;
    base + usize::from(idx < rem)
}

fn percentile_f32(vals: &mut [f32], pct: f32) -> f32 {
    if vals.is_empty() {
        return 0.0;
    }
    vals.sort_by(|a, b| a.total_cmp(b));
    let idx = (((vals.len() - 1) as f32) * pct).round() as usize;
    vals[idx.min(vals.len() - 1)]
}

fn median_u32(vals: &mut [u32]) -> u32 {
    if vals.is_empty() {
        return 0;
    }
    vals.sort_unstable();
    vals[vals.len() / 2]
}

fn run_single_seed(config: &BalanceConfig, seed: u64, minutes: f32, bots: usize) -> SimMetrics {
    let mut cfg = config.clone();
    cfg.world.bot_count = bots;
    let tick_rate = cfg.world.tick_rate.max(1);
    let dt = 1.0 / f32::from(tick_rate);
    let total_ticks = ((minutes * 60.0) * f32::from(tick_rate)).round() as u32;

    let mut world = World::new(cfg, seed);
    world.sim_fair_respawn = true;
    world.metrics_enabled = true;

    for _ in 0..total_ticks {
        let _ = world.step(dt);
    }

    // Record final scores of still-living bots
    for p in world.players.values() {
        if p.is_bot && !p.is_hive {
            let idx = usize::from(p.bot_archetype).min(NUM_BOT_PROFILES - 1);
            world.metrics.profile_final_scores[idx].push(p.score);
        }
    }
    world.metrics
}

fn run_batch(
    balance_path: &str,
    seeds: usize,
    seed_start: u64,
    minutes: f32,
    bots: usize,
    threads: usize,
) -> AggregatedReport {
    let raw = fs::read_to_string(balance_path)
        .unwrap_or_else(|e| panic!("Failed to read {balance_path}: {e}"));
    let config = BalanceConfig::from_json(&raw)
        .unwrap_or_else(|e| panic!("Failed to parse {balance_path}: {e}"));

    let started = Instant::now();
    let next_idx = AtomicUsize::new(0);
    let worker_count = threads.max(1).min(seeds.max(1));

    let per_seed: Vec<SimMetrics> = std::thread::scope(|s| {
        let mut handles = Vec::with_capacity(worker_count);
        for _ in 0..worker_count {
            let cfg_ref = &config;
            let idx_ref = &next_idx;
            handles.push(s.spawn(move || {
                let mut local = Vec::new();
                loop {
                    let i = idx_ref.fetch_add(1, Ordering::Relaxed);
                    if i >= seeds {
                        break;
                    }
                    let seed = seed_start + (i as u64);
                    local.push((i, run_single_seed(cfg_ref, seed, minutes, bots)));
                }
                local
            }));
        }
        let mut collected: Vec<(usize, SimMetrics)> = Vec::with_capacity(seeds);
        for h in handles {
            collected.extend(h.join().expect("sim worker panicked"));
        }
        collected.sort_unstable_by_key(|&(i, _)| i);
        collected.into_iter().map(|(_, m)| m).collect()
    });

    let wall_sec = started.elapsed().as_secs_f64();

    // Aggregate across all seeds
    let mut agg = SimMetrics::default();
    for m in per_seed {
        agg.ticks += m.ticks;
        agg.total_sec += m.total_sec;
        for i in 0..NUM_BOT_PROFILES {
            agg.profile_top3_ticks[i] += m.profile_top3_ticks[i];
            agg.profile_alive_ticks[i] += m.profile_alive_ticks[i];
            agg.profile_combat_ticks[i] += m.profile_combat_ticks[i];
            agg.profile_deaths[i] += m.profile_deaths[i];
            agg.profile_kills[i] += m.profile_kills[i];
            agg.profile_spawns[i] += m.profile_spawns[i];
            agg.profile_engines_ticks[i] += m.profile_engines_ticks[i];
            agg.profile_base_speed_sum_ticks[i] += m.profile_base_speed_sum_ticks[i];
            agg.profile_lv3_alive_ticks[i] += m.profile_lv3_alive_ticks[i];
            agg.profile_lv3_engines_ticks[i] += m.profile_lv3_engines_ticks[i];
            agg.profile_lv3_speed_sum_ticks[i] += m.profile_lv3_speed_sum_ticks[i];
            agg.profile_lv3_turrets_ticks[i] += m.profile_lv3_turrets_ticks[i];
            agg.profile_lv3_factories_ticks[i] += m.profile_lv3_factories_ticks[i];
            agg.profile_lv3_generators_ticks[i] += m.profile_lv3_generators_ticks[i];
            agg.profile_lv3_nodes_ticks[i] += m.profile_lv3_nodes_ticks[i];
            for s in 0..6 {
                agg.profile_dmg_by_src[i][s] += m.profile_dmg_by_src[i][s];
            }
            agg.profile_final_scores[i].extend_from_slice(&m.profile_final_scores[i]);
            for j in 0..NUM_BOT_PROFILES {
                agg.kill_matrix[i][j] += m.kill_matrix[i][j];
            }
        }
        agg.time_to_lv2_sec.extend(m.time_to_lv2_sec);
        agg.time_to_lv3_sec.extend(m.time_to_lv3_sec);
        agg.time_to_hive_kill_sec.extend(m.time_to_hive_kill_sec);
        agg.lv1_lifetimes_sec.extend(m.lv1_lifetimes_sec);
        for r in 0..3 {
            agg.pvp_hq_kills_by_ring[r] += m.pvp_hq_kills_by_ring[r];
            agg.pvp_unit_kills_by_ring[r] += m.pvp_unit_kills_by_ring[r];
            agg.turret_mode_ticks[r] += m.turret_mode_ticks[r];
            agg.hq_death_causes[r] += m.hq_death_causes[r];
            agg.pressure_field_deaths_by_src[r] += m.pressure_field_deaths_by_src[r];
            agg.drones_alive_ring_ticks[r] += m.drones_alive_ring_ticks[r];
            agg.cross_ring_kills_by_pair[r] += m.cross_ring_kills_by_pair[r];
        }
        for p in 0..2 {
            agg.pressure_field_deaths_by_profile[p] += m.pressure_field_deaths_by_profile[p];
            agg.cross_ring_kills_by_cause[p] += m.cross_ring_kills_by_cause[p];
        }
        agg.lv3_base_ticks += m.lv3_base_ticks;
        agg.lv3_nodes_sum_ticks += m.lv3_nodes_sum_ticks;
        agg.turret_ready_with_target_ticks += m.turret_ready_with_target_ticks;
        agg.turret_starved_ticks += m.turret_starved_ticks;
        agg.cross_ring_kills += m.cross_ring_kills;
        agg.cross_ring_victim_in_home_ring += m.cross_ring_victim_in_home_ring;
        agg.cross_ring_victim_ventured_out += m.cross_ring_victim_ventured_out;
        agg.beacons_destroyed += m.beacons_destroyed;
        agg.beacon_contestants_sum += m.beacon_contestants_sum;
        agg.beacon_ttk_sec.extend(m.beacon_ttk_sec);
        agg.pressure_field_drone_deaths += m.pressure_field_drone_deaths;
        agg.hive_intercept_kills += m.hive_intercept_kills;
        agg.total_modules_destroyed += m.total_modules_destroyed;
        agg.bfs_cascade_modules_lost += m.bfs_cascade_modules_lost;
        agg.repair_uses += m.repair_uses;
        agg.repair_energy_spent += m.repair_energy_spent;
        agg.total_energy_earned_all += m.total_energy_earned_all;
        agg.repair_saves += m.repair_saves;
        agg.tp_attack_count += m.tp_attack_count;
        agg.tp_escape_count += m.tp_escape_count;
        agg.tp_escape_survived += m.tp_escape_survived;
        agg.tp_escape_lv3_attempts += m.tp_escape_lv3_attempts;
        agg.tp_escape_lv3_survived += m.tp_escape_lv3_survived;
        for s in 0..4 {
            agg.score_by_source[s] += m.score_by_source[s];
        }
        agg.factories_destroyed += m.factories_destroyed;
        agg.engines_destroyed += m.engines_destroyed;
        agg.los_total_shots += m.los_total_shots;
        agg.los_redirected_shots += m.los_redirected_shots;
        agg.bot_squad_cmd_switches += m.bot_squad_cmd_switches;
        agg.essence_orbs_spawned_amount += m.essence_orbs_spawned_amount;
        agg.essence_orbs_collected_amount += m.essence_orbs_collected_amount;
        agg.essence_orbs_expired_amount += m.essence_orbs_expired_amount;
        agg.hive_punitive_triggers_unprotected += m.hive_punitive_triggers_unprotected;
        agg.hive_punitive_triggers_defended += m.hive_punitive_triggers_defended;
        agg.shielded_attack_attempts += m.shielded_attack_attempts;
    }

    let total_top3: u64 = agg.profile_top3_ticks.iter().sum::<u64>().max(1);
    let mut global_dmg = [0_u64; 6];
    let mut profiles = Vec::with_capacity(NUM_BOT_PROFILES);
    for (i, &pid) in BotProfileId::ALL.iter().enumerate() {
        let alive = agg.profile_alive_ticks[i].max(1);
        let lv3_alive = agg.profile_lv3_alive_ticks[i].max(1) as f64;
        let k = agg.profile_kills[i];
        let d = agg.profile_deaths[i];
        let slots = profile_bot_slots(bots, i);
        let top3_pct = (agg.profile_top3_ticks[i] as f64 / total_top3 as f64) * 100.0;
        let top3_per_slot = top3_pct / (slots.max(1) as f64);
        let mut p_dmg_sum = 0_u64;
        for s in 0..6 {
            p_dmg_sum += agg.profile_dmg_by_src[i][s];
            global_dmg[s] += agg.profile_dmg_by_src[i][s];
        }
        let p_dmg_denom = p_dmg_sum.max(1) as f64;
        let dmg_share_pct = [
            agg.profile_dmg_by_src[i][0] as f64 / p_dmg_denom * 100.0,
            agg.profile_dmg_by_src[i][1] as f64 / p_dmg_denom * 100.0,
            agg.profile_dmg_by_src[i][2] as f64 / p_dmg_denom * 100.0,
            agg.profile_dmg_by_src[i][3] as f64 / p_dmg_denom * 100.0,
            agg.profile_dmg_by_src[i][4] as f64 / p_dmg_denom * 100.0,
            agg.profile_dmg_by_src[i][5] as f64 / p_dmg_denom * 100.0,
        ];
        let avg_lv3_build = if agg.profile_lv3_alive_ticks[i] > 0 {
            [
                agg.profile_lv3_turrets_ticks[i] as f64 / lv3_alive,
                agg.profile_lv3_factories_ticks[i] as f64 / lv3_alive,
                agg.profile_lv3_generators_ticks[i] as f64 / (3.0 * lv3_alive),
                agg.profile_lv3_engines_ticks[i] as f64 / lv3_alive,
                agg.profile_lv3_nodes_ticks[i] as f64 / lv3_alive,
            ]
        } else {
            [0.0; 5]
        };
        profiles.push(ProfileSummary {
            profile: pid.name().to_string(),
            ru: pid.short_ru().to_string(),
            bot_slots: slots,
            top3_share_pct: top3_pct,
            top3_per_slot_pct: top3_per_slot,
            combat_uptime_pct: (agg.profile_combat_ticks[i] as f64 / alive as f64) * 100.0,
            median_score: median_u32(&mut agg.profile_final_scores[i]),
            kills: k,
            deaths: d,
            lives_count: agg.profile_spawns[i],
            kd: f64::from(k) / f64::from(d.max(1)),
            avg_engines_per_base: agg.profile_engines_ticks[i] as f64 / alive as f64,
            avg_base_speed: agg.profile_base_speed_sum_ticks[i] / alive as f64,
            avg_lv3_engines: agg.profile_lv3_engines_ticks[i] as f64 / lv3_alive,
            avg_lv3_speed: agg.profile_lv3_speed_sum_ticks[i] / lv3_alive,
            avg_lv3_build,
            dmg_share_pct,
        });
    }
    let global_dmg_denom = global_dmg.iter().sum::<u64>().max(1) as f64;
    let global_dmg_share_pct = [
        global_dmg[0] as f64 / global_dmg_denom * 100.0,
        global_dmg[1] as f64 / global_dmg_denom * 100.0,
        global_dmg[2] as f64 / global_dmg_denom * 100.0,
        global_dmg[3] as f64 / global_dmg_denom * 100.0,
        global_dmg[4] as f64 / global_dmg_denom * 100.0,
        global_dmg[5] as f64 / global_dmg_denom * 100.0,
    ];
    let tmode_denom = agg.turret_mode_ticks.iter().sum::<u64>().max(1) as f64;
    let turret_mode_share_pct = [
        agg.turret_mode_ticks[0] as f64 / tmode_denom * 100.0,
        agg.turret_mode_ticks[1] as f64 / tmode_denom * 100.0,
        agg.turret_mode_ticks[2] as f64 / tmode_denom * 100.0,
    ];

    let total_min = (agg.total_sec / 60.0).max(0.001);
    let total_ticks = agg.ticks.max(1) as f64;
    let total_causes = agg.hq_death_causes.iter().sum::<u32>().max(1) as f64;
    let total_bot_alive_ticks: u64 = agg.profile_alive_ticks.iter().sum();
    let tick_rate_f = f64::from(config.world.tick_rate.max(1));
    let total_bot_min = (total_bot_alive_ticks as f64 / (tick_rate_f * 60.0)).max(0.001);
    let total_spawns: u32 = agg.profile_spawns.iter().sum();
    let lv2_upgrades = agg.time_to_lv2_sec.len();
    let orb_spawned = agg.essence_orbs_spawned_amount.max(1.0);

    AggregatedReport {
        balance_path: balance_path.to_string(),
        seeds,
        minutes,
        bots,
        wall_sec,
        profiles,
        kill_matrix: agg.kill_matrix,
        pacing_lv2_med_sec: percentile_f32(&mut agg.time_to_lv2_sec, 0.50),
        pacing_lv2_p90_sec: percentile_f32(&mut agg.time_to_lv2_sec, 0.90),
        pacing_lv3_med_sec: percentile_f32(&mut agg.time_to_lv3_sec, 0.50),
        pacing_lv3_p90_sec: percentile_f32(&mut agg.time_to_lv3_sec, 0.90),
        pacing_hive_med_sec: percentile_f32(&mut agg.time_to_hive_kill_sec, 0.50),
        lv1_lifetime_med_sec: percentile_f32(&mut agg.lv1_lifetimes_sec, 0.50),
        pvp_hq_kills_per_min_ring: [
            f64::from(agg.pvp_hq_kills_by_ring[0]) / total_min,
            f64::from(agg.pvp_hq_kills_by_ring[1]) / total_min,
            f64::from(agg.pvp_hq_kills_by_ring[2]) / total_min,
        ],
        pvp_unit_kills_per_min_ring: [
            f64::from(agg.pvp_unit_kills_by_ring[0]) / total_min,
            f64::from(agg.pvp_unit_kills_by_ring[1]) / total_min,
            f64::from(agg.pvp_unit_kills_by_ring[2]) / total_min,
        ],
        hq_death_causes_pct: [
            f64::from(agg.hq_death_causes[0]) / total_causes * 100.0,
            f64::from(agg.hq_death_causes[1]) / total_causes * 100.0,
            f64::from(agg.hq_death_causes[2]) / total_causes * 100.0,
        ],
        turret_starvation_pct: (agg.turret_starved_ticks as f64
            / agg.turret_ready_with_target_ticks.max(1) as f64)
            * 100.0,
        cross_ring_kills: agg.cross_ring_kills,
        cross_ring_kills_by_pair: agg.cross_ring_kills_by_pair,
        cross_ring_kills_by_cause: agg.cross_ring_kills_by_cause,
        cross_ring_victim_in_home_ring: agg.cross_ring_victim_in_home_ring,
        cross_ring_victim_ventured_out: agg.cross_ring_victim_ventured_out,
        beacons_destroyed: agg.beacons_destroyed,
        beacon_contestants_avg: if agg.beacons_destroyed > 0 {
            agg.beacon_contestants_sum as f64 / f64::from(agg.beacons_destroyed)
        } else {
            0.0
        },
        beacon_ttk_med_sec: percentile_f32(&mut agg.beacon_ttk_sec, 0.50),
        dmg_share_pct: global_dmg_share_pct,
        turret_mode_share_pct,
        pressure_field_drone_deaths: agg.pressure_field_drone_deaths,
        pressure_field_deaths_by_src: agg.pressure_field_deaths_by_src,
        pressure_field_deaths_by_profile: agg.pressure_field_deaths_by_profile,
        hive_intercept_kills: agg.hive_intercept_kills,
        avg_drones_alive_ring: [
            agg.drones_alive_ring_ticks[0] as f64 / total_ticks,
            agg.drones_alive_ring_ticks[1] as f64 / total_ticks,
            agg.drones_alive_ring_ticks[2] as f64 / total_ticks,
        ],
        avg_nodes_per_lv3_base: agg.lv3_nodes_sum_ticks as f64 / agg.lv3_base_ticks.max(1) as f64,
        bfs_cascade_loss_pct: (agg.bfs_cascade_modules_lost as f64
            / agg.total_modules_destroyed.max(1) as f64)
            * 100.0,
        repair_uses: agg.repair_uses,
        repair_save_rate_pct: (f64::from(agg.repair_saves) / f64::from(agg.repair_uses.max(1)))
            * 100.0,
        repair_energy_share_pct: (agg.repair_energy_spent / agg.total_energy_earned_all.max(1.0))
            * 100.0,
        tp_attack_count: agg.tp_attack_count,
        tp_escape_count: agg.tp_escape_count,
        escape_tp_success_pct: (f64::from(agg.tp_escape_survived)
            / f64::from(agg.tp_escape_count.max(1)))
            * 100.0,
        escape_tp_lv3_success_pct: (f64::from(agg.tp_escape_lv3_survived)
            / f64::from(agg.tp_escape_lv3_attempts.max(1)))
            * 100.0,
        score_share_by_source_pct: {
            let sum = agg.score_by_source.iter().sum::<u64>().max(1) as f64;
            [
                agg.score_by_source[0] as f64 / sum * 100.0,
                agg.score_by_source[1] as f64 / sum * 100.0,
                agg.score_by_source[2] as f64 / sum * 100.0,
                agg.score_by_source[3] as f64 / sum * 100.0,
            ]
        },
        factories_destroyed_per_min: f64::from(agg.factories_destroyed) / total_min,
        engines_destroyed_per_min: f64::from(agg.engines_destroyed) / total_min,
        los_redirected_shots_pct: (agg.los_redirected_shots as f64
            / agg.los_total_shots.max(1) as f64)
            * 100.0,
        squad_cmd_switches_per_min: agg.bot_squad_cmd_switches as f64 / total_bot_min,
        essence_orbs_collected_pct: (agg.essence_orbs_collected_amount / orb_spawned) * 100.0,
        essence_orbs_expired_pct: (agg.essence_orbs_expired_amount / orb_spawned) * 100.0,
        hive_punitive_triggers_unprotected: agg.hive_punitive_triggers_unprotected,
        hive_punitive_triggers_defended: agg.hive_punitive_triggers_defended,
        shielded_attack_attempts: agg.shielded_attack_attempts,
        lv1_to_lv2_conversion_pct: (lv2_upgrades as f64 / f64::from(total_spawns.max(1))) * 100.0,
    }
}

fn print_report(r: &AggregatedReport) {
    println!(
        "\n=== Stratio sim-runner | {} | {} seeds x {:.0}m | {} bots | wall {:.2}s ===",
        r.balance_path, r.seeds, r.minutes, r.bots, r.wall_sec
    );
    println!("\n[1] Archetype Matrix:");
    println!(
        "{:<15} {:>5} {:>8} {:>9} {:>9} {:>8} {:>6} {:>6} {:>6} {:>6} {:>5} {:>6} {:>6} {:>7}",
        "Profile", "Slots", "Top3%", "Top3/Sl%", "Combat%", "MedScr", "Kills", "Death", "Lives", "K/D", "Eng", "Spd", "L3Eng", "L3Spd"
    );
    for p in &r.profiles {
        println!(
            "{:<15} {:>5} {:>7.1}% {:>8.2}% {:>8.1}% {:>8} {:>6} {:>6} {:>6} {:>6.2} {:>5.2} {:>6.1} {:>6.2} {:>7.1}",
            p.profile,
            p.bot_slots,
            p.top3_share_pct,
            p.top3_per_slot_pct,
            p.combat_uptime_pct,
            p.median_score,
            p.kills,
            p.deaths,
            p.lives_count,
            p.kd,
            p.avg_engines_per_base,
            p.avg_base_speed,
            p.avg_lv3_engines,
            p.avg_lv3_speed
        );
    }

    println!("\n[1b] Lv3 Build (Tur/Fab/GenHex/Eng/Node) & Damage Share:");
    println!(
        "{:<15} {:>5} {:>5} {:>6} {:>5} {:>5}  | {:>7} {:>7} {:>7} {:>7}",
        "Profile", "Tur", "Fab", "GenHx", "Eng", "Node", "Raider", "Gunner", "Titan", "Turret"
    );
    for p in &r.profiles {
        println!(
            "{:<15} {:>5.2} {:>5.2} {:>6.2} {:>5.2} {:>5.2}  | {:>6.1}% {:>6.1}% {:>6.1}% {:>6.1}%",
            p.profile,
            p.avg_lv3_build[0],
            p.avg_lv3_build[1],
            p.avg_lv3_build[2],
            p.avg_lv3_build[3],
            p.avg_lv3_build[4],
            p.dmg_share_pct[0],
            p.dmg_share_pct[1],
            p.dmg_share_pct[2],
            p.dmg_share_pct[3] + p.dmg_share_pct[4] + p.dmg_share_pct[5],
        );
    }
    println!(
        "{:<15} {:>30}  | {:>6.1}% {:>6.1}% {:>6.1}% {:>6.1}%",
        "ALL",
        "",
        r.dmg_share_pct[0],
        r.dmg_share_pct[1],
        r.dmg_share_pct[2],
        r.dmg_share_pct[3] + r.dmg_share_pct[4] + r.dmg_share_pct[5],
    );
    println!(
        "  dmg_share_by_unit: Raider={:.1}% Archer={:.1}% Titan={:.1}% | TurretAuto={:.1}% Plasma={:.1}% Siege={:.1}%",
        r.dmg_share_pct[0],
        r.dmg_share_pct[1],
        r.dmg_share_pct[2],
        r.dmg_share_pct[3],
        r.dmg_share_pct[4],
        r.dmg_share_pct[5],
    );
    println!(
        "  turret_mode_share (Lv2-3): Auto={:.1}% Plasma={:.1}% Siege={:.1}%",
        r.turret_mode_share_pct[0],
        r.turret_mode_share_pct[1],
        r.turret_mode_share_pct[2],
    );

    println!("\n[2] Pacing & Survival:");
    println!(
        "  Lv1->Lv2: med {:.0}s / p90 {:.0}s | Lv2->Lv3: med {:.0}s / p90 {:.0}s | Hive kill: med {:.0}s | Lv1 lifetime: med {:.0}s",
        r.pacing_lv2_med_sec,
        r.pacing_lv2_p90_sec,
        r.pacing_lv3_med_sec,
        r.pacing_lv3_p90_sec,
        r.pacing_hive_med_sec,
        r.lv1_lifetime_med_sec,
    );

    println!("\n[3] Ring Activity & HQ Death Causes:");
    println!(
        "  PvP HQ kills/min:   R1={:.2}  R2={:.2}  R3={:.2}",
        r.pvp_hq_kills_per_min_ring[0], r.pvp_hq_kills_per_min_ring[1], r.pvp_hq_kills_per_min_ring[2]
    );
    println!(
        "  PvP Unit kills/min: R1={:.1}  R2={:.1}  R3={:.1}",
        r.pvp_unit_kills_per_min_ring[0], r.pvp_unit_kills_per_min_ring[1], r.pvp_unit_kills_per_min_ring[2]
    );
    println!(
        "  Avg drones alive:   R1={:.1}  R2={:.1}  R3={:.1}",
        r.avg_drones_alive_ring[0], r.avg_drones_alive_ring[1], r.avg_drones_alive_ring[2]
    );
    println!(
        "  HQ Death Causes:    Drones={:.1}%  TurretDrop={:.1}%  Combined={:.1}%",
        r.hq_death_causes_pct[0], r.hq_death_causes_pct[1], r.hq_death_causes_pct[2]
    );

    println!("\n[4] Mechanical Diagnostics:");
    println!("  turret_starvation_pct:       {:.2}%", r.turret_starvation_pct);
    println!("  avg_nodes_per_lv3_base:      {:.2}", r.avg_nodes_per_lv3_base);
    println!(
        "  beacons:                     destroyed={}  contestants_avg={:.2}  ttk_med={:.1}s",
        r.beacons_destroyed, r.beacon_contestants_avg, r.beacon_ttk_med_sec
    );
    println!(
        "  cross_ring_kills / pressure_deaths / hive_intercepts: {} / {} / {}",
        r.cross_ring_kills, r.pressure_field_drone_deaths, r.hive_intercept_kills
    );
    println!(
        "  cross_ring_breakdown:        r2->r1={}  r3->r2={}  r3->r1={} | drones={}  turret/combo={} | home_ring={}  ventured_out={}",
        r.cross_ring_kills_by_pair[0],
        r.cross_ring_kills_by_pair[1],
        r.cross_ring_kills_by_pair[2],
        r.cross_ring_kills_by_cause[0],
        r.cross_ring_kills_by_cause[1],
        r.cross_ring_victim_in_home_ring,
        r.cross_ring_victim_ventured_out,
    );
    println!(
        "  pressure_deaths_by_src:      garrison={}  combat={}  reinforce={}",
        r.pressure_field_deaths_by_src[0],
        r.pressure_field_deaths_by_src[1],
        r.pressure_field_deaths_by_src[2]
    );
    println!(
        "  pressure_deaths_by_profile:  border_bully={}  other={}",
        r.pressure_field_deaths_by_profile[0], r.pressure_field_deaths_by_profile[1]
    );
    println!("  bfs_cascade_loss_pct:        {:.2}%", r.bfs_cascade_loss_pct);
    println!(
        "  repair: uses={}  save_rate={:.1}%  energy_share={:.2}%",
        r.repair_uses, r.repair_save_rate_pct, r.repair_energy_share_pct
    );
    println!(
        "  teleport: atk={}  esc={}  esc_ok={:.1}%  esc_lv3_ok={:.1}%",
        r.tp_attack_count, r.tp_escape_count, r.escape_tp_success_pct, r.escape_tp_lv3_success_pct
    );
    println!(
        "  score_share_by_source:       drones={:.1}%  modules={:.1}%  hq={:.1}%  pve={:.1}%",
        r.score_share_by_source_pct[0],
        r.score_share_by_source_pct[1],
        r.score_share_by_source_pct[2],
        r.score_share_by_source_pct[3],
    );
    println!(
        "  factories/engines destr/min: {:.2} / {:.2} | los_redirected_shots_pct: {:.1}%",
        r.factories_destroyed_per_min, r.engines_destroyed_per_min, r.los_redirected_shots_pct
    );
    println!(
        "  bot_ai:                      squad_switches/min={:.1}  shielded_atk={}  lv1->lv2_conv={:.1}%",
        r.squad_cmd_switches_per_min, r.shielded_attack_attempts, r.lv1_to_lv2_conversion_pct
    );
    println!(
        "  essence_orbs:                collected={:.1}%  expired={:.1}% | hive_punish: unprot={}  def={}",
        r.essence_orbs_collected_pct,
        r.essence_orbs_expired_pct,
        r.hive_punitive_triggers_unprotected,
        r.hive_punitive_triggers_defended,
    );

    println!("\n[5] Kill Matrix (rows=killer, cols=victim):");
    print!("{:<14}", "");
    for p in BotProfileId::ALL {
        print!("{:>6}", &p.name()[..5]);
    }
    println!();
    for (i, p) in BotProfileId::ALL.iter().enumerate() {
        print!("{:<14}", p.name());
        for j in 0..NUM_BOT_PROFILES {
            print!("{:>6}", r.kill_matrix[i][j]);
        }
        println!();
    }
}

fn print_diff(a: &AggregatedReport, b: &AggregatedReport) {
    println!("\n=== A/B Diff (New - Baseline) ===");
    println!(
        "  Lv1 lifetime med: {:+.0}s | Lv2 med: {:+.0}s | Lv3 med: {:+.0}s",
        b.lv1_lifetime_med_sec - a.lv1_lifetime_med_sec,
        b.pacing_lv2_med_sec - a.pacing_lv2_med_sec,
        b.pacing_lv3_med_sec - a.pacing_lv3_med_sec,
    );
    println!(
        "  Turret starvation: {:+.2}% | BFS cascade: {:+.2}% | Escape Lv3 ok: {:+.1}% | Pressure deaths: {:+}",
        b.turret_starvation_pct - a.turret_starvation_pct,
        b.bfs_cascade_loss_pct - a.bfs_cascade_loss_pct,
        b.escape_tp_lv3_success_pct - a.escape_tp_lv3_success_pct,
        (b.pressure_field_drone_deaths as i64) - (a.pressure_field_drone_deaths as i64),
    );
    println!(
        "  PvP Unit kills/min: R1={:+.1}  R2={:+.1}  R3={:+.1}",
        b.pvp_unit_kills_per_min_ring[0] - a.pvp_unit_kills_per_min_ring[0],
        b.pvp_unit_kills_per_min_ring[1] - a.pvp_unit_kills_per_min_ring[1],
        b.pvp_unit_kills_per_min_ring[2] - a.pvp_unit_kills_per_min_ring[2],
    );
    println!(
        "  Bot AI: squad_sw/min={:+.1} | orbs_col={:+.1}% | shielded_atk={:+} | lv1->lv2_conv={:+.1}% | beacons={:+}",
        b.squad_cmd_switches_per_min - a.squad_cmd_switches_per_min,
        b.essence_orbs_collected_pct - a.essence_orbs_collected_pct,
        (b.shielded_attack_attempts as i64) - (a.shielded_attack_attempts as i64),
        b.lv1_to_lv2_conversion_pct - a.lv1_to_lv2_conversion_pct,
        (b.beacons_destroyed as i64) - (a.beacons_destroyed as i64),
    );
    for i in 0..NUM_BOT_PROFILES {
        let a_slots = if a.profiles[i].bot_slots > 0 {
            a.profiles[i].bot_slots
        } else {
            profile_bot_slots(a.bots, i)
        };
        let a_per_slot = if a.profiles[i].top3_per_slot_pct > 0.0 {
            a.profiles[i].top3_per_slot_pct
        } else {
            a.profiles[i].top3_share_pct / (a_slots.max(1) as f64)
        };
        println!(
            "  {:<14} Top3%: {:+.1}%  Top3/Sl%: {:+.2}%  MedScore: {:+}",
            b.profiles[i].profile,
            b.profiles[i].top3_share_pct - a.profiles[i].top3_share_pct,
            b.profiles[i].top3_per_slot_pct - a_per_slot,
            (b.profiles[i].median_score as i64) - (a.profiles[i].median_score as i64),
        );
    }
}

fn main() {
    let args: Vec<String> = env::args().collect();
    let mut balance_path = "config/balance.json".to_string();
    let mut compare_path: Option<String> = None;
    let mut json_out: Option<String> = None;
    let mut seeds: usize = 20;
    let mut seed_start: u64 = 1000;
    let mut minutes: f32 = 20.0;
    let mut bots: usize = 16;
    let mut threads: usize = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--balance" if i + 1 < args.len() => {
                balance_path = args[i + 1].clone();
                i += 2;
            }
            "--compare" if i + 1 < args.len() => {
                compare_path = Some(args[i + 1].clone());
                i += 2;
            }
            "--json" if i + 1 < args.len() => {
                json_out = Some(args[i + 1].clone());
                i += 2;
            }
            "--seeds" if i + 1 < args.len() => {
                seeds = args[i + 1].parse().unwrap_or(20);
                i += 2;
            }
            "--seed-start" if i + 1 < args.len() => {
                seed_start = args[i + 1].parse().unwrap_or(1000);
                i += 2;
            }
            "--minutes" if i + 1 < args.len() => {
                minutes = args[i + 1].parse().unwrap_or(20.0);
                i += 2;
            }
            "--bots" if i + 1 < args.len() => {
                bots = args[i + 1].parse().unwrap_or(16);
                i += 2;
            }
            "--threads" if i + 1 < args.len() => {
                threads = args[i + 1].parse().unwrap_or(threads);
                i += 2;
            }
            _ => i += 1,
        }
    }

    let report_a = run_batch(&balance_path, seeds, seed_start, minutes, bots, threads);
    print_report(&report_a);

    if let Some(ref cmp) = compare_path {
        let raw_cmp = fs::read_to_string(cmp)
            .unwrap_or_else(|e| panic!("Failed to read --compare {cmp}: {e}"));
        if let Ok(baseline_report) = serde_json::from_str::<AggregatedReport>(&raw_cmp) {
            println!("\nLoaded baseline report from {cmp}");
            print_diff(&baseline_report, &report_a);
        } else {
            let report_b = run_batch(cmp, seeds, seed_start, minutes, bots, threads);
            print_report(&report_b);
            print_diff(&report_a, &report_b);
        }
    }

    if let Some(ref out_path) = json_out {
        let payload = serde_json::to_string_pretty(&report_a).expect("serialize report");
        fs::write(out_path, payload).expect("write json report");
        println!("\nSaved JSON report to {out_path}");
    }
}
