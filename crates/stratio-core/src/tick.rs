//! Оркестратор 6-фазного цикла симуляции тика `20` Гц (`docs/architecture.md` §8).
//! Координирует подсистемы `pve`, `building`, `movement`, `drone`, `combat` и `vision` над `WorldState`.

use crate::building::{self, BaseGrid};
use crate::combat::{self, HitAttribution};
use crate::config::BalanceConfig;
use crate::drone;
use crate::economy::EconomyState;
use crate::movement;
use crate::pve;
use crate::vision;
use crate::world::{CoreEvent, WorldState};

/// Продвигает мир комнаты на один фиксированный тик (`dt_sec = 0.05` с на `20` Гц).
/// Вызывает 4 публичные фазы последовательно (единая реализация и для игры, и для профайлера).
pub fn step_tick(world: &mut WorldState, dt_sec: f32, balance: &BalanceConfig) {
    step_tick_with_events(world, dt_sec, balance, None);
}

/// Продвигает мир на один тик и при `Some(events)` записывает чистые доменные факты боя/разрушений.
pub fn step_tick_with_events(
    world: &mut WorldState,
    dt_sec: f32,
    balance: &BalanceConfig,
    mut events: Option<&mut Vec<CoreEvent>>,
) {
    phase_economy(world, dt_sec, balance);
    phase_movement(world, dt_sec, balance);
    let hits = phase_combat(world, dt_sec, balance, events.as_deref_mut());
    phase_destructions(world, &hits, dt_sec, balance, events);
}

/// Детерминированный локальный шаг одной базы: пассивный доход Энергии, плавный ремонт и руины.
/// Переиспользуется и сервером (`phase_economy` на 20 Гц), и WASM-клиентом (`step_frame` на 60 FPS).
pub fn step_base_local(
    grid: &mut BaseGrid,
    economy: &mut EconomyState,
    is_hive: bool,
    dt_sec: f32,
    balance: &BalanceConfig,
) {
    let income = building::income_per_sec(grid, balance);
    let cap = building::effective_energy_cap(grid, is_hive, balance);
    economy.add_energy(income * dt_sec, cap);
    economy.clamp_energy(cap);
    building::step_repairs(grid, dt_sec);
    building::step_ruins(grid, dt_sec);
}

/// Фаза 2: инкремент тика, очистка буферов боя, таймеры, щиты, доход, ремонты, руины, спавн Казарм и Аттракторы.
pub fn phase_economy(world: &mut WorldState, dt_sec: f32, balance: &BalanceConfig) {
    world.tick = world.tick.wrapping_add(1);
    world.combat.begin_tick();

    pve::step_attractors(&mut world.attractors, world.tick, &world.bases, dt_sec, balance);
    for base in world.bases.values_mut() {
        base.survival_sec += dt_sec;
        base.combat.shield.tick(dt_sec);
        base.combat.last_attacked_sec = (base.combat.last_attacked_sec + dt_sec).min(999.0);

        let is_hive = base.is_hive();
        step_base_local(&mut base.grid, &mut base.economy, is_hive, dt_sec, balance);
        drone::step_barracks_for_base(&mut world.drones, base, dt_sec, balance);
    }
}

/// Фаза 3: движение баз (Движки, гравитация колец, Гиперпрыжок, скольжение дисками), дронов и выталкивание из щитов.
pub fn phase_movement(world: &mut WorldState, dt_sec: f32, balance: &BalanceConfig) {
    movement::step_base_movements(&mut world.bases, &mut world.drones.items, dt_sec, balance);
    drone::step_drones(
        &mut world.drones.items,
        &world.bases,
        &world.attractors.items,
        dt_sec,
        balance,
    );
    combat::push_drones_out_of_shields(&world.bases, &mut world.drones.items, balance);
}

/// Фаза 4: бой (`hitscan` + контактный `melee` + PvE-бой против активных Аттракторов).
/// Возвращает список попаданий `HitAttribution` для передачи в `phase_destructions`.
pub fn phase_combat(
    world: &mut WorldState,
    dt_sec: f32,
    balance: &BalanceConfig,
    mut events: Option<&mut Vec<CoreEvent>>,
) -> Vec<HitAttribution> {
    let (mut shots, mut hits) = combat::step_hitscan(
        &mut world.bases,
        &mut world.drones.items,
        dt_sec,
        balance,
        events.as_deref_mut(),
    );
    let (mut melee_events, melee_hits) = combat::step_melee(
        &mut world.bases,
        &mut world.drones.items,
        dt_sec,
        balance,
        events.as_deref_mut(),
    );
    hits.extend(melee_hits);
    pve::step_attractor_combat(
        &mut world.bases,
        &mut world.drones.items,
        &mut world.attractors.items,
        &mut shots,
        &mut melee_events,
        &mut hits,
        balance,
        events,
    );
    world.combat.last_hitscan_shots = shots;
    world.combat.last_melee_hits = melee_events;
    hits
}

/// Фаза 5: разрушения, BFS-каскад, награды (включая Улей), смерть Ядра (`GameOver`),
/// автосброс пустого отряда и деградация скрытых туманом `SquadTarget::Entity` -> `Point`.
pub fn phase_destructions(
    world: &mut WorldState,
    hits: &[HitAttribution],
    dt_sec: f32,
    balance: &BalanceConfig,
    events: Option<&mut Vec<CoreEvent>>,
) {
    let outcome = combat::resolve_destructions(
        &mut world.bases,
        &mut world.drones,
        &mut world.combat.red_fog,
        hits,
        dt_sec,
        balance,
        events,
    );
    pve::apply_hive_kill_rewards(
        &mut world.bases,
        &outcome.hive_module_kills,
        &outcome.hive_hq_kills,
        balance,
    );
    world.combat.last_game_overs = outcome.game_overs;

    drone::clear_empty_squad_orders(&world.drones, &mut world.bases);
    vision::degrade_hidden_squad_targets(world, balance);
}
