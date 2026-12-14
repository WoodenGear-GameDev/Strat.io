//! Оркестратор 6-фазного цикла симуляции тика `20` Гц (`docs/architecture.md` §8).
//! Координирует подсистемы `attractor`, `building`, `movement`, `drone` и `combat` над `WorldState`.

use crate::attractor;
use crate::building;
use crate::combat::{self, CoreEvent, HitAttribution};
use crate::config::BalanceConfig;
use crate::movement;
use crate::world::WorldState;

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

/// Фаза 2: инкремент тика, очистка буферов боя, таймеры, щиты, доход, ремонты, руины, спавн Казарм и Аттракторы.
pub fn phase_economy(world: &mut WorldState, dt_sec: f32, balance: &BalanceConfig) {
    world.tick = world.tick.wrapping_add(1);
    world.combat.begin_tick();

    world
        .attractors
        .step(world.tick, &world.bases, dt_sec, balance);
    for base in world.bases.values_mut() {
        base.survival_sec += dt_sec;
        base.combat.shield.tick(dt_sec);
        base.combat.last_attacked_sec = (base.combat.last_attacked_sec + dt_sec).min(999.0);
        base.economy.step_income(&base.grid, balance, dt_sec);
        if base.is_hive() {
            // Потолок Энергии Улья жёстко ограничен `hive.energy_cap` (`900.0`).
            base.economy.energy = base.economy.energy.min(balance.pve.hive.energy_cap);
        }
        building::step_repairs(&mut base.grid, dt_sec);
        building::step_ruins(&mut base.grid, dt_sec);
        world.drones.step_barracks_for_base(base, dt_sec, balance);
    }
}

/// Фаза 3: движение баз (Движки, гравитация колец, Гиперпрыжок, скольжение дисками), дронов и выталкивание из щитов.
pub fn phase_movement(world: &mut WorldState, dt_sec: f32, balance: &BalanceConfig) {
    movement::step_base_movements(&mut world.bases, &mut world.drones.items, dt_sec, balance);
    world.drones.step_drones(&world.bases, dt_sec, balance);

    let shielded: Vec<(u32, f32, f32, f32)> = world
        .bases
        .values()
        .filter(|b| b.combat.has_shield())
        .map(|b| (b.id, b.x, b.y, movement::zone_radius(b.grid.hq_level(), balance)))
        .collect();
    movement::push_drones_out_of_shields(&mut world.drones.items, &shielded, balance);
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
    attractor::step_attractor_combat(
        &mut world.bases,
        &mut world.drones.items,
        &mut world.attractors.items,
        &mut shots,
        &mut melee_events,
        balance,
        events,
    );
    world.combat.last_hitscan_shots = shots;
    world.combat.last_melee_hits = melee_events;
    hits
}

/// Фаза 5: разрушения, BFS-каскад, награды, смерть Ядра (`GameOver`) и автосброс пустого отряда.
pub fn phase_destructions(
    world: &mut WorldState,
    hits: &[HitAttribution],
    dt_sec: f32,
    balance: &BalanceConfig,
    events: Option<&mut Vec<CoreEvent>>,
) {
    world.combat.last_game_overs = combat::resolve_destructions(
        &mut world.bases,
        &mut world.drones,
        &mut world.combat.red_fog,
        hits,
        dt_sec,
        balance,
        events,
    );
    world.drones.clear_empty_squad_orders(&mut world.bases);
}
