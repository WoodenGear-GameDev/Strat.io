//! Агрегация метрик по всем сидам (перцентили `p50`/`p90`), 5-блочный консольный отчёт,
//! сохранение/загрузка JSON и A/B-сравнение (`Новый - Baseline`).

use std::path::Path;

use serde::{Deserialize, Serialize};
use stratio_core::config::BalanceConfig;

use crate::metrics::SeedMetrics;

/// Статистика выборки: количество наблюдений, медиана (`p50`) и 90-й перцентиль (`p90`).
#[derive(Serialize, Deserialize)]
pub struct QuantileStats {
    pub count: usize,
    pub p50: f32,
    pub p90: f32,
}

/// Агрегированные показатели одного архетипа по всем прогнанным сидам.
#[derive(Serialize, Deserialize)]
pub struct ArchetypeReport {
    pub id: String,
    pub avg_slots: f32,
    pub top3_pct: f32,
    pub top3_per_slot_pct: f32,
    pub combat_pct: f32,
    pub med_score: f32,
    pub kills: u32,
    pub deaths: u32,
    pub spawns: u32,
    pub kd: f32,
    pub avg_speed: f32,
    /// Средний состав базы на `HQ Lv3`: `[Turrets, Barracks, Generators, Nodes, Engines]`.
    pub lv3_build: [f32; 5],
    /// Доля урона (%) по 6 источникам: `[Raider, Shooter, Titan, Autocannon, Plasma, Siege]`.
    pub damage_share_pct: [f32; 6],
    pub kill_matrix: Vec<u32>,
}

/// Единый сериализуемый отчёт пакетного прогона (для консоли, JSON `--out` и `--compare`).
#[derive(Serialize, Deserialize)]
pub struct AggregatedReport {
    pub seeds: usize,
    pub minutes: f32,
    pub archetypes: Vec<ArchetypeReport>,
    pub time_to_lv2: QuantileStats,
    pub time_to_lv3: QuantileStats,
    pub lv1_lifetime: QuantileStats,
    pub hive_kill_time: QuantileStats,
    pub hq_kills_per_min: [f32; 3],
    pub drone_kills_per_min: [f32; 3],
    pub avg_drones_by_ring: [f32; 3],
    /// Кросс-кольцевые убийства HQ: `[R2->R1, R3->R2, R3->R1]`.
    pub cross_ring_hq_kills: [u32; 3],
    /// Причины гибели HQ (%): `[чисто дроны, турельный дроп, комбо]`.
    pub hq_death_cause_pct: [f32; 3],
    pub turret_starved_per_min: f32,
    pub cascade_pct: f32,
    pub barracks_per_min: f32,
    pub engines_per_min: f32,
    pub pressure_deaths_garrison: u32,
    pub pressure_deaths_squad: u32,
    pub repairs_per_min: f32,
    pub teleports_per_min: f32,
    pub squad_orders_per_min: f32,
    pub attractors_destroyed: u32,
    pub attractor_ttk: QuantileStats,
    pub attractor_avg_participants: f32,
    pub hive_kills: u32,
}

/// Объединяет результаты всех сидов в единый `AggregatedReport` с расчётом `p50`/`p90` и нормировок.
pub fn aggregate(
    results: &[SeedMetrics],
    minutes: f32,
    ticks_per_sec: f32,
    balance: &BalanceConfig,
) -> AggregatedReport {
    let arch_count = balance.ai.archetypes.len();
    let total_ticks: u64 = results.iter().map(|r| r.total_ticks as u64).sum();
    let total_mins = ((total_ticks as f64) / (ticks_per_sec as f64 * 60.0)).max(1e-6);

    let mut archetypes = Vec::with_capacity(arch_count);
    for i in 0..arch_count {
        let spawns: u32 = results.iter().map(|r| r.archetypes[i].spawns).sum();
        let kills: u32 = results.iter().map(|r| r.archetypes[i].kills).sum();
        let deaths: u32 = results.iter().map(|r| r.archetypes[i].deaths).sum();
        let alive: u64 = results.iter().map(|r| r.archetypes[i].alive_ticks).sum();
        let combat: u64 = results.iter().map(|r| r.archetypes[i].combat_ticks).sum();
        let top3: u64 = results.iter().map(|r| r.archetypes[i].top3_ticks).sum();
        let speed_sum: f64 = results.iter().map(|r| r.archetypes[i].speed_sum).sum();

        let avg_slots = if total_ticks > 0 {
            (alive as f64 / total_ticks as f64) as f32
        } else {
            0.0
        };
        let top3_pct = if total_ticks > 0 {
            ((top3 as f64) * 100.0 / (total_ticks as f64 * 3.0)) as f32
        } else {
            0.0
        };
        let top3_per_slot_pct = if avg_slots > 0.01 {
            top3_pct / avg_slots
        } else {
            0.0
        };
        let combat_pct = if alive > 0 {
            ((combat as f64) * 100.0 / alive as f64) as f32
        } else {
            0.0
        };
        let avg_speed = if alive > 0 {
            (speed_sum / alive as f64) as f32
        } else {
            0.0
        };
        let kd = if deaths > 0 {
            kills as f32 / deaths as f32
        } else {
            kills as f32
        };

        let mut scores: Vec<f32> = results
            .iter()
            .flat_map(|r| r.archetypes[i].final_scores.iter().copied())
            .collect();
        let med_score = compute_quantiles(&mut scores).p50;

        let lv3_t: u64 = results.iter().map(|r| r.archetypes[i].lv3_ticks).sum();
        let lv3_div = lv3_t.max(1) as f64;
        let lv3_build = [
            (results.iter().map(|r| r.archetypes[i].lv3_turrets_sum).sum::<u64>() as f64 / lv3_div) as f32,
            (results.iter().map(|r| r.archetypes[i].lv3_barracks_sum).sum::<u64>() as f64 / lv3_div) as f32,
            (results.iter().map(|r| r.archetypes[i].lv3_gens_sum).sum::<u64>() as f64 / lv3_div) as f32,
            (results.iter().map(|r| r.archetypes[i].lv3_nodes_sum).sum::<u64>() as f64 / lv3_div) as f32,
            (results.iter().map(|r| r.archetypes[i].lv3_engines_sum).sum::<u64>() as f64 / lv3_div) as f32,
        ];

        let mut dmg_sums = [0.0f64; 6];
        for r in results {
            for k in 0..6 {
                dmg_sums[k] += r.archetypes[i].damage_by_source[k];
            }
        }
        let total_dmg: f64 = dmg_sums.iter().sum();
        let mut damage_share_pct = [0.0f32; 6];
        if total_dmg > 0.0 {
            for k in 0..6 {
                damage_share_pct[k] = ((dmg_sums[k] * 100.0) / total_dmg) as f32;
            }
        }

        let mut kill_matrix = vec![0u32; arch_count];
        for r in results {
            for j in 0..arch_count {
                kill_matrix[j] += r.archetypes[i].kill_matrix[j];
            }
        }

        archetypes.push(ArchetypeReport {
            id: balance.ai.archetypes[i].id.clone(),
            avg_slots,
            top3_pct,
            top3_per_slot_pct,
            combat_pct,
            med_score,
            kills,
            deaths,
            spawns,
            kd,
            avg_speed,
            lv3_build,
            damage_share_pct,
            kill_matrix,
        });
    }

    let mut lv2_s: Vec<f32> = results.iter().flat_map(|r| r.time_to_lv2_sec.iter().copied()).collect();
    let mut lv3_s: Vec<f32> = results.iter().flat_map(|r| r.time_to_lv3_sec.iter().copied()).collect();
    let mut lv1_l: Vec<f32> = results.iter().flat_map(|r| r.lv1_lifetimes_sec.iter().copied()).collect();
    let mut hive_t: Vec<f32> = results.iter().flat_map(|r| r.hive_kill_times_sec.iter().copied()).collect();
    let mut attr_ttk_s: Vec<f32> = results.iter().flat_map(|r| r.attractor_ttk_sec.iter().copied()).collect();

    let hq_kills_per_min = [0, 1, 2].map(|k| {
        (results.iter().map(|r| r.hq_kills_by_ring[k]).sum::<u32>() as f64 / total_mins) as f32
    });
    let drone_kills_per_min = [0, 1, 2].map(|k| {
        (results.iter().map(|r| r.drone_kills_by_ring[k]).sum::<u32>() as f64 / total_mins) as f32
    });
    let avg_drones_by_ring = [0, 1, 2].map(|k| {
        (results.iter().map(|r| r.alive_drones_ticks_by_ring[k]).sum::<u64>() as f64
            / total_ticks.max(1) as f64) as f32
    });
    let cross_ring_hq_kills = [0, 1, 2].map(|k| {
        results.iter().map(|r| r.cross_ring_hq_kills[k]).sum()
    });
    let cause_raw = [0, 1, 2].map(|k| results.iter().map(|r| r.hq_death_cause[k]).sum::<u32>());
    let cause_sum = (cause_raw[0] + cause_raw[1] + cause_raw[2]).max(1) as f32;
    let hq_death_cause_pct = cause_raw.map(|c| (c as f32) * 100.0 / cause_sum);

    let starved: u64 = results.iter().map(|r| r.turret_starved_ticks).sum();
    let direct: u32 = results.iter().map(|r| r.modules_destroyed_direct).sum();
    let cascade: u32 = results.iter().map(|r| r.modules_destroyed_cascade).sum();
    let mod_total = (direct + cascade).max(1) as f32;
    let bar_d: u32 = results.iter().map(|r| r.barracks_destroyed).sum();
    let eng_d: u32 = results.iter().map(|r| r.engines_destroyed).sum();
    let attr_d: u32 = results.iter().map(|r| r.attractors_destroyed).sum();
    let attr_p: u32 = results.iter().map(|r| r.attractor_participants_sum).sum();

    AggregatedReport {
        seeds: results.len(),
        minutes,
        archetypes,
        time_to_lv2: compute_quantiles(&mut lv2_s),
        time_to_lv3: compute_quantiles(&mut lv3_s),
        lv1_lifetime: compute_quantiles(&mut lv1_l),
        hive_kill_time: compute_quantiles(&mut hive_t),
        hq_kills_per_min,
        drone_kills_per_min,
        avg_drones_by_ring,
        cross_ring_hq_kills,
        hq_death_cause_pct,
        turret_starved_per_min: (starved as f64 / total_mins) as f32,
        cascade_pct: (cascade as f32) * 100.0 / mod_total,
        barracks_per_min: (bar_d as f64 / total_mins) as f32,
        engines_per_min: (eng_d as f64 / total_mins) as f32,
        pressure_deaths_garrison: results.iter().map(|r| r.pressure_deaths_garrison).sum(),
        pressure_deaths_squad: results.iter().map(|r| r.pressure_deaths_squad).sum(),
        repairs_per_min: (results.iter().map(|r| r.repair_cmds).sum::<u32>() as f64 / total_mins) as f32,
        teleports_per_min: (results.iter().map(|r| r.teleport_cmds).sum::<u32>() as f64 / total_mins) as f32,
        squad_orders_per_min: (results.iter().map(|r| r.squad_order_cmds).sum::<u32>() as f64 / total_mins) as f32,
        attractors_destroyed: attr_d,
        attractor_ttk: compute_quantiles(&mut attr_ttk_s),
        attractor_avg_participants: if attr_d > 0 { attr_p as f32 / attr_d as f32 } else { 0.0 },
        hive_kills: results.iter().map(|r| r.hive_kills).sum(),
    }
}

/// Печатает 5-блочный консольный отчёт (`PROTOTYPE_SIMULATION_AND_LOGGING.md` §2.5).
pub fn print_report(r: &AggregatedReport) {
    println!("\n[1] МАТРИЦА АРХЕТИПОВ ({} сидов × {:.1} мин)", r.seeds, r.minutes);
    println!(
        "{:<15} | {:>5} | {:>6} | {:>7} | {:>6} | {:>6} | {:>9} | {:>5} | {:>5}",
        "Archetype", "Slots", "Top3%", "Top3/Sl", "Cmbt%", "MedSc", "K/D (Sp)", "K/D", "Spd"
    );
    for a in &r.archetypes {
        println!(
            "{:<15} | {:>5.2} | {:>5.1}% | {:>6.1}% | {:>5.1}% | {:>6.0} | {:>2}/{:<2}({:>2}) | {:>5.2} | {:>5.0}",
            a.id, a.avg_slots, a.top3_pct, a.top3_per_slot_pct, a.combat_pct, a.med_score,
            a.kills, a.deaths, a.spawns, a.kd, a.avg_speed
        );
    }

    println!("\n    Lv3-билд (T/B/G/N/E) и доли урона (%: Rdr/Sht/Tit | AC/Plz/Sge):");
    for a in &r.archetypes {
        let b = a.lv3_build;
        let d = a.damage_share_pct;
        println!(
            "    {:<15} | {:>3.1}/{:.1}/{:.1}/{:.1}/{:.1} | {:>4.0}/{:>4.0}/{:>4.0} | {:>4.0}/{:>4.0}/{:>4.0}",
            a.id, b[0], b[1], b[2], b[3], b[4], d[0], d[1], d[2], d[3], d[4], d[5]
        );
    }

    println!("\n[2] ТЕМП И ВЫЖИВАЕМОСТЬ (p50 / p90, сек):");
    println!(
        "    Lv1->Lv2: {} | Lv2->Lv3: {} | Hive kill: {} | Lv1 life: {}",
        fmt_q(&r.time_to_lv2),
        fmt_q(&r.time_to_lv3),
        fmt_q(&r.hive_kill_time),
        fmt_q(&r.lv1_lifetime)
    );

    println!("\n[3] АКТИВНОСТЬ ПО КОЛЬЦАМ И ПРИЧИНЫ ГИБЕЛИ HQ:");
    println!(
        "    HQ/min: [{:.2}, {:.2}, {:.2}] | Drones/min: [{:.1}, {:.1}, {:.1}] | AvgDrones: [{:.1}, {:.1}, {:.1}]",
        r.hq_kills_per_min[0], r.hq_kills_per_min[1], r.hq_kills_per_min[2],
        r.drone_kills_per_min[0], r.drone_kills_per_min[1], r.drone_kills_per_min[2],
        r.avg_drones_by_ring[0], r.avg_drones_by_ring[1], r.avg_drones_by_ring[2]
    );
    println!(
        "    HQ cause: Drones {:.0}% / Turrets {:.0}% / Combo {:.0}% | CrossRing(R2>1,R3>2,R3>1): {:?}",
        r.hq_death_cause_pct[0], r.hq_death_cause_pct[1], r.hq_death_cause_pct[2],
        r.cross_ring_hq_kills
    );

    println!("\n[4] МЕХАНИЧЕСКАЯ ДИАГНОСТИКА:");
    println!(
        "    Turret starved/min: {:.2} | BFS cascade: {:.1}% | Barracks/min: {:.2} | Engines/min: {:.2}",
        r.turret_starved_per_min, r.cascade_pct, r.barracks_per_min, r.engines_per_min
    );
    println!(
        "    Pressure deaths (Gar/Sq): {}/{} | Cmds/min (Rep/TP/Sq): {:.2}/{:.2}/{:.1}",
        r.pressure_deaths_garrison, r.pressure_deaths_squad,
        r.repairs_per_min, r.teleports_per_min, r.squad_orders_per_min
    );
    println!(
        "    Attractors: {} (TTK {}, avg part {:.2}) | Hive kills: {}",
        r.attractors_destroyed, fmt_q(&r.attractor_ttk), r.attractor_avg_participants, r.hive_kills
    );

    println!("\n[5] МАТРИЦА УБИЙСТВ HQ (строка = убийца, столбец = жертва):");
    print!("    {:<15}", "");
    for a in &r.archetypes {
        let short: String = a.id.chars().take(5).collect();
        print!(" | {:>5}", short);
    }
    println!();
    for a in &r.archetypes {
        print!("    {:<15}", a.id);
        for &val in &a.kill_matrix {
            print!(" | {:>5}", val);
        }
        println!();
    }
}

/// Печатает таблицу дельт `Новый - Baseline` для A/B-сравнения (`--compare`).
pub fn print_diff(curr: &AggregatedReport, base: &AggregatedReport) {
    println!("\n=== A/B DIFF (Новый - Baseline) ===");
    println!(
        "{:<15} | {:>7} | {:>8} | {:>7} | {:>7}",
        "Archetype", "dTop3%", "dTop3/Sl", "dMedSc", "dK/D"
    );
    for a in &curr.archetypes {
        if let Some(b) = base.archetypes.iter().find(|x| x.id == a.id) {
            println!(
                "{:<15} | {:>+6.1}% | {:>+7.1}% | {:>+7.0} | {:>+7.2}",
                a.id,
                a.top3_pct - b.top3_pct,
                a.top3_per_slot_pct - b.top3_per_slot_pct,
                a.med_score - b.med_score,
                a.kd - b.kd
            );
        }
    }
    println!(
        "Темп p50: dLv2={:+.1}s | dLv3={:+.1}s | dStarved/m={:+.2} | dCasc={:+.1}% | dAttr={:+} | dHive={:+}",
        curr.time_to_lv2.p50 - base.time_to_lv2.p50,
        curr.time_to_lv3.p50 - base.time_to_lv3.p50,
        curr.turret_starved_per_min - base.turret_starved_per_min,
        curr.cascade_pct - base.cascade_pct,
        (curr.attractors_destroyed as i64) - (base.attractors_destroyed as i64),
        (curr.hive_kills as i64) - (base.hive_kills as i64)
    );
}

/// Сохраняет `AggregatedReport` в форматированный JSON-файл.
pub fn save_json(path: &Path, report: &AggregatedReport) -> Result<(), String> {
    let text = serde_json::to_string_pretty(report)
        .map_err(|err| format!("сериализация JSON: {err}"))?;
    std::fs::write(path, text).map_err(|err| format!("запись {}: {err}", path.display()))
}

/// Загружает ранее сохранённый baseline-отчёт из JSON-файла.
pub fn load_json(path: &Path) -> Result<AggregatedReport, String> {
    let text = std::fs::read_to_string(path)
        .map_err(|err| format!("чтение {}: {err}", path.display()))?;
    serde_json::from_str(&text).map_err(|err| format!("парсинг {}: {err}", path.display()))
}

fn compute_quantiles(samples: &mut [f32]) -> QuantileStats {
    if samples.is_empty() {
        return QuantileStats {
            count: 0,
            p50: 0.0,
            p90: 0.0,
        };
    }
    samples.sort_by(|a, b| a.total_cmp(b));
    let n = samples.len();
    let p50 = samples[(n - 1) * 50 / 100];
    let p90 = samples[(n - 1) * 90 / 100];
    QuantileStats { count: n, p50, p90 }
}

fn fmt_q(q: &QuantileStats) -> String {
    if q.count == 0 {
        "— (0)".to_string()
    } else {
        format!("{:.0}/{:.0} (n={})", q.p50, q.p90, q.count)
    }
}
