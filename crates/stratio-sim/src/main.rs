//! Headless-симулятор Stratio: многопоточный детерминированный прогон матчей
//! поверх чистого `stratio-core` без сети и ожидания реального времени (`docs/roadmap.md`).

mod jsonl;
mod metrics;
mod profiler;
mod report;

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use stratio_core::ai::{self, AiState};
use stratio_core::command;
use stratio_core::config::{BalanceConfig, BalanceSources};
use stratio_core::tick;
use stratio_core::world::{CoreEvent, WorldState};

use jsonl::JsonlLogger;
use metrics::{MetricsTracker, SeedMetrics};

/// Фиксированный шаг симуляции (`20` Гц = `0.05` с).
const TICK_DT_SEC: f32 = 0.05;
const TICKS_PER_SEC: f32 = 20.0;

/// Параметры командной строки одного запуска симулятора.
struct SimArgs {
    seeds: usize,
    seed_start: u64,
    minutes: f32,
    threads: usize,
    balance_dir: Option<PathBuf>,
    out_json: Option<PathBuf>,
    compare_path: Option<PathBuf>,
    profile: bool,
    jsonl_path: Option<PathBuf>,
}

fn main() {
    let args = match parse_args() {
        Ok(Some(a)) => a,
        Ok(None) => return,
        Err(msg) => {
            eprintln!("Ошибка аргументов: {msg}");
            std::process::exit(1);
        }
    };

    let balance = match load_balance(args.balance_dir.as_deref()) {
        Ok(cfg) => cfg,
        Err(err) => {
            eprintln!("Ошибка загрузки баланса: {err}");
            std::process::exit(1);
        }
    };

    let total_ticks = (args.minutes * 60.0 * TICKS_PER_SEC).round().max(1.0) as u32;
    if args.profile {
        let prof = profiler::run_profiled_seed(args.seed_start, total_ticks, TICK_DT_SEC, &balance);
        profiler::print_profile(&prof);
        return;
    }

    if let Some(ref jsonl_path) = args.jsonl_path {
        let mut logger = match JsonlLogger::create(jsonl_path, args.seed_start, TICKS_PER_SEC, &balance) {
            Ok(l) => l,
            Err(err) => {
                eprintln!("Ошибка JSONL-логгера: {err}");
                std::process::exit(1);
            }
        };
        let single = run_single_seed(args.seed_start, total_ticks, &balance, Some(&mut logger));
        logger.finish();
        println!("JSONL-лог записан: {}", jsonl_path.display());
        let agg = report::aggregate(&[single], args.minutes, TICKS_PER_SEC, &balance);
        report::print_report(&agg);
        return;
    }

    let started = Instant::now();
    let results = run_batch(&args, total_ticks, &balance);
    let elapsed_sec = started.elapsed().as_secs_f64();

    let total_sim_ticks = (args.seeds as u64) * (total_ticks as u64);
    let ticks_per_sec = if elapsed_sec > 0.0 {
        total_sim_ticks as f64 / elapsed_sec
    } else {
        0.0
    };

    println!(
        "=== Stratio Sim: {} сидов ({}..={}), {:.1} мин ({} тиков), {} потоков ===",
        args.seeds,
        args.seed_start,
        args.seed_start + args.seeds.saturating_sub(1) as u64,
        args.minutes,
        total_ticks,
        args.threads
    );
    println!(
        "Время: {:.2} с | Скорость: {:.0} тиков/с ({:.1}x реального времени)",
        elapsed_sec,
        ticks_per_sec,
        ticks_per_sec / (TICKS_PER_SEC as f64)
    );

    let agg = report::aggregate(&results, args.minutes, TICKS_PER_SEC, &balance);
    report::print_report(&agg);

    if let Some(ref out_path) = args.out_json
        && let Err(err) = report::save_json(out_path, &agg)
    {
        eprintln!("Ошибка сохранения JSON: {err}");
        std::process::exit(1);
    }

    if let Some(ref cmp_path) = args.compare_path {
        let baseline = if cmp_path.is_dir() {
            let base_cfg = match load_balance(Some(cmp_path)) {
                Ok(c) => c,
                Err(err) => {
                    eprintln!("Ошибка загрузки baseline-баланса: {err}");
                    std::process::exit(1);
                }
            };
            let base_res = run_batch(&args, total_ticks, &base_cfg);
            let base_agg = report::aggregate(&base_res, args.minutes, TICKS_PER_SEC, &base_cfg);
            println!("\n=== BASELINE ({}) ===", cmp_path.display());
            report::print_report(&base_agg);
            base_agg
        } else {
            match report::load_json(cmp_path) {
                Ok(b) => b,
                Err(err) => {
                    eprintln!("Ошибка загрузки baseline JSON: {err}");
                    std::process::exit(1);
                }
            }
        };
        report::print_diff(&agg, &baseline);
    }
}

/// Разбирает флаги CLI (`--seeds`, `--seed-start`, `--minutes`, `--threads`, `--balance`, `--help`).
fn parse_args() -> Result<Option<SimArgs>, String> {
    let default_threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    let mut args = SimArgs {
        seeds: 8,
        seed_start: 1,
        minutes: 15.0,
        threads: default_threads,
        balance_dir: None,
        out_json: None,
        compare_path: None,
        profile: false,
        jsonl_path: None,
    };

    let mut iter = std::env::args().skip(1);
    while let Some(flag) = iter.next() {
        match flag.as_str() {
            "-h" | "--help" => {
                println!(
                    "Использование: stratio-sim [--seeds N] [--seed-start S] [--minutes M] [--threads T] [--balance DIR] [--out FILE.json] [--compare BASE.json|DIR] [--profile] [--jsonl FILE.jsonl]"
                );
                return Ok(None);
            }
            "--seeds" => {
                let val = iter.next().ok_or("ожидалось число после --seeds")?;
                args.seeds = val.parse::<usize>().map_err(|_| "неверный --seeds")?;
                if args.seeds == 0 {
                    return Err("--seeds должен быть >= 1".to_string());
                }
            }
            "--seed-start" => {
                let val = iter.next().ok_or("ожидалось число после --seed-start")?;
                args.seed_start = val.parse::<u64>().map_err(|_| "неверный --seed-start")?;
            }
            "--minutes" => {
                let val = iter.next().ok_or("ожидалось число после --minutes")?;
                args.minutes = val.parse::<f32>().map_err(|_| "неверный --minutes")?;
                if !args.minutes.is_finite() || args.minutes <= 0.0 {
                    return Err("--minutes должен быть > 0".to_string());
                }
            }
            "--threads" => {
                let val = iter.next().ok_or("ожидалось число после --threads")?;
                args.threads = val.parse::<usize>().map_err(|_| "неверный --threads")?;
                if args.threads == 0 {
                    return Err("--threads должен быть >= 1".to_string());
                }
            }
            "--balance" => {
                let val = iter.next().ok_or("ожидался путь после --balance")?;
                args.balance_dir = Some(PathBuf::from(val));
            }
            "--out" => {
                let val = iter.next().ok_or("ожидался путь после --out")?;
                args.out_json = Some(PathBuf::from(val));
            }
            "--compare" => {
                let val = iter.next().ok_or("ожидался путь после --compare")?;
                args.compare_path = Some(PathBuf::from(val));
            }
            "--profile" => {
                args.profile = true;
            }
            "--jsonl" => {
                let val = iter.next().ok_or("ожидался путь после --jsonl")?;
                args.jsonl_path = Some(PathBuf::from(val));
            }
            other => return Err(format!("неизвестный аргумент: {other}")),
        }
    }
    Ok(Some(args))
}

/// Загружает `BalanceConfig` из вшитых дефолтов, переопределяя только файлы, найденные в `dir`.
fn load_balance(dir: Option<&Path>) -> Result<BalanceConfig, String> {
    let Some(dir) = dir else {
        return Ok(BalanceConfig::embedded());
    };
    if !dir.is_dir() {
        return Err(format!("директория не найдена: {}", dir.display()));
    }

    let world = read_optional_toml(dir, "world.toml")?;
    let buildings = read_optional_toml(dir, "buildings.toml")?;
    let economy = read_optional_toml(dir, "economy.toml")?;
    let drones = read_optional_toml(dir, "drones.toml")?;
    let combat = read_optional_toml(dir, "combat.toml")?;
    let pve = read_optional_toml(dir, "pve.toml")?;
    let ai = read_optional_toml(dir, "ai.toml")?;

    let mut sources = BalanceSources::embedded();
    if let Some(ref text) = world {
        sources.world = text;
    }
    if let Some(ref text) = buildings {
        sources.buildings = text;
    }
    if let Some(ref text) = economy {
        sources.economy = text;
    }
    if let Some(ref text) = drones {
        sources.drones = text;
    }
    if let Some(ref text) = combat {
        sources.combat = text;
    }
    if let Some(ref text) = pve {
        sources.pve = text;
    }
    if let Some(ref text) = ai {
        sources.ai = text;
    }
    BalanceConfig::from_toml_sources(&sources)
}

/// Читает `dir/<name>`, если файл существует, иначе возвращает `Ok(None)` для фолбека на embedded.
fn read_optional_toml(dir: &Path, name: &str) -> Result<Option<String>, String> {
    let path = dir.join(name);
    if !path.exists() {
        return Ok(None);
    }
    std::fs::read_to_string(&path)
        .map(Some)
        .map_err(|err| format!("{}: {err}", path.display()))
}

/// Прогоняет `args.seeds` сидов в `args.threads` потоках с динамической раздачей через `AtomicUsize`.
fn run_batch(args: &SimArgs, total_ticks: u32, balance: &BalanceConfig) -> Vec<SeedMetrics> {
    let next_idx = AtomicUsize::new(0);
    let collected: Mutex<Vec<SeedMetrics>> = Mutex::new(Vec::with_capacity(args.seeds));
    let worker_count = args.threads.min(args.seeds);

    std::thread::scope(|scope| {
        for _ in 0..worker_count {
            scope.spawn(|| {
                loop {
                    let idx = next_idx.fetch_add(1, Ordering::Relaxed);
                    if idx >= args.seeds {
                        break;
                    }
                    let seed = args.seed_start + idx as u64;
                    let metrics = run_single_seed(seed, total_ticks, balance, None);
                    if let Ok(mut guard) = collected.lock() {
                        guard.push(metrics);
                    }
                }
            });
        }
    });

    let mut results = collected.into_inner().unwrap_or_default();
    results.sort_by_key(|r| r.seed);
    results
}

/// Прогоняет один полностью изолированный детерминированный матч на `total_ticks` тиков.
fn run_single_seed(
    seed: u64,
    total_ticks: u32,
    balance: &BalanceConfig,
    mut logger: Option<&mut JsonlLogger>,
) -> SeedMetrics {
    let mut world = WorldState::with_seed(balance, seed);
    let mut ai_state = AiState::with_seed(balance, seed);
    let mut events: Vec<CoreEvent> = Vec::with_capacity(64);
    let mut tracker = MetricsTracker::new(seed, total_ticks, balance.ai.archetypes.len());

    for tick_idx in 0..total_ticks {
        let tick_num = tick_idx + 1;
        let match_sec = (tick_num as f32) * TICK_DT_SEC;
        let (ai_cmds, room_actions) =
            ai::collect_ai_commands(&world, &mut ai_state, TICK_DT_SEC, balance);
        for action in room_actions {
            command::apply_room_action(&mut world, action, balance);
        }
        for (participant_id, cmd) in ai_cmds {
            let applied = command::apply_command(&mut world, participant_id, cmd, balance).is_ok();
            tracker.record_command(&cmd, applied);
            if let Some(log) = logger.as_deref_mut() {
                log.record_command(
                    tick_num,
                    match_sec,
                    participant_id,
                    &cmd,
                    applied,
                    &world,
                    &ai_state,
                    balance,
                );
            }
        }

        events.clear();
        tick::step_tick_with_events(&mut world, TICK_DT_SEC, balance, Some(&mut events));

        tracker.record_events(&events, &ai_state, match_sec);
        tracker.record_tick(&world, &ai_state, TICK_DT_SEC, balance);
        if let Some(log) = logger.as_deref_mut() {
            log.record_events(tick_num, match_sec, &events, &ai_state, balance);
            log.record_tick(tick_num, match_sec, &world, &ai_state, balance);
        }
    }

    tracker.finish(&world)
}
