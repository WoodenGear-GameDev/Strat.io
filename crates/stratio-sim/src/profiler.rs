//! Пофазовое профилирование тика (`--profile`) поверх 4 публичных фаз `stratio_core::tick`
//! и Фазы 1 `ai::collect_ai_commands`. Все замеры `Instant` живут строго снаружи `stratio-core`.

use std::time::Instant;

use stratio_core::ai::{self, AiState};
use stratio_core::command;
use stratio_core::config::BalanceConfig;
use stratio_core::tick;
use stratio_core::world::WorldState;

/// Бюджет одного тика при частоте `20` Гц в микросекундах (`50` мс = `50_000` мкс).
const TICK_BUDGET_US: f64 = 50_000.0;

/// Длительность 5 фаз одного тика (в наносекундах) и число сущностей в этот момент.
#[derive(Clone, Copy, Default)]
pub struct TickTimings {
    pub tick: u32,
    pub ai_ns: u64,
    pub economy_ns: u64,
    pub movement_ns: u64,
    pub combat_ns: u64,
    pub destructions_ns: u64,
    pub bases: usize,
    pub drones: usize,
}

impl TickTimings {
    pub fn total_ns(&self) -> u64 {
        self.ai_ns + self.economy_ns + self.movement_ns + self.combat_ns + self.destructions_ns
    }
}

/// Итоги профилирования одного сида: накопленные суммы по фазам и самый тяжёлый (пиковый) тик.
pub struct ProfileSummary {
    pub seed: u64,
    pub total_ticks: u32,
    pub sum: TickTimings,
    pub peak: TickTimings,
}

/// Прогоняет один матч на `total_ticks` тиков, замеряя каждую фазу тика по отдельности.
pub fn run_profiled_seed(
    seed: u64,
    total_ticks: u32,
    dt_sec: f32,
    balance: &BalanceConfig,
) -> ProfileSummary {
    let mut world = WorldState::with_seed(balance, seed);
    let mut ai_state = AiState::with_seed(balance, seed);
    let mut sum = TickTimings::default();
    let mut peak = TickTimings::default();

    for tick_idx in 0..total_ticks {
        let t0 = Instant::now();
        let (ai_cmds, room_actions) =
            ai::collect_ai_commands(&world, &mut ai_state, dt_sec, balance);
        for action in room_actions {
            command::apply_room_action(&mut world, action, balance);
        }
        for (participant_id, cmd) in ai_cmds {
            let _ = command::apply_command(&mut world, participant_id, cmd, balance);
        }
        let ai_ns = t0.elapsed().as_nanos() as u64;

        let t1 = Instant::now();
        tick::phase_economy(&mut world, dt_sec, balance);
        let economy_ns = t1.elapsed().as_nanos() as u64;

        let t2 = Instant::now();
        tick::phase_movement(&mut world, dt_sec, balance);
        let movement_ns = t2.elapsed().as_nanos() as u64;

        let t3 = Instant::now();
        let (hits, static_hits) = tick::phase_combat(&mut world, dt_sec, balance, None);
        let combat_ns = t3.elapsed().as_nanos() as u64;

        let t4 = Instant::now();
        tick::phase_destructions(&mut world, &hits, &static_hits, dt_sec, balance, None);
        let destructions_ns = t4.elapsed().as_nanos() as u64;

        let sample = TickTimings {
            tick: tick_idx + 1,
            ai_ns,
            economy_ns,
            movement_ns,
            combat_ns,
            destructions_ns,
            bases: world.bases.len(),
            drones: world.drones.items.len(),
        };

        sum.ai_ns += ai_ns;
        sum.economy_ns += economy_ns;
        sum.movement_ns += movement_ns;
        sum.combat_ns += combat_ns;
        sum.destructions_ns += destructions_ns;

        if sample.total_ns() > peak.total_ns() {
            peak = sample;
        }
    }

    ProfileSummary {
        seed,
        total_ticks,
        sum,
        peak,
    }
}

/// Печатает таблицу среднего времени по фазам (мкс, доля %) и раскладку пикового тика.
pub fn print_profile(p: &ProfileSummary) {
    let ticks = p.total_ticks.max(1) as f64;
    let total_sum_ns = p.sum.total_ns().max(1) as f64;
    let avg_total_us = (total_sum_ns / ticks) / 1000.0;
    let peak_total_us = (p.peak.total_ns() as f64) / 1000.0;

    println!(
        "\n=== PROFILE: seed={} ({} тиков, бюджет 20 Гц = {:.0} мкс) ===",
        p.seed, p.total_ticks, TICK_BUDGET_US
    );
    println!(
        "{:<22} | {:>10} | {:>7} | {:>12}",
        "Фаза тика", "Средн (мкс)", "Доля %", "Пик (мкс)"
    );
    println!("-------------------------------------------------------------");

    let rows = [
        ("1. AI + Commands", p.sum.ai_ns, p.peak.ai_ns),
        ("2. Economy & Timers", p.sum.economy_ns, p.peak.economy_ns),
        ("3. Movement & Drones", p.sum.movement_ns, p.peak.movement_ns),
        ("4. Combat (Hit/Mel/P)", p.sum.combat_ns, p.peak.combat_ns),
        ("5. Destructions", p.sum.destructions_ns, p.peak.destructions_ns),
    ];
    for (name, sum_ns, peak_ns) in rows {
        let avg_us = (sum_ns as f64 / ticks) / 1000.0;
        let share = (sum_ns as f64) * 100.0 / total_sum_ns;
        let pk_us = (peak_ns as f64) / 1000.0;
        println!(
            "{:<22} | {:>10.1} | {:>6.1}% | {:>12.1}",
            name, avg_us, share, pk_us
        );
    }
    println!("-------------------------------------------------------------");
    println!(
        "{:<22} | {:>10.1} | {:>6.1}% | {:>12.1} (тик #{}, bases={}, drones={})",
        "ИТОГО",
        avg_total_us,
        (avg_total_us * 100.0) / TICK_BUDGET_US,
        peak_total_us,
        p.peak.tick,
        p.peak.bases,
        p.peak.drones
    );
}
