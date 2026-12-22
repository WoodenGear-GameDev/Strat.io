//! Оркестратор 6-фазного цикла симуляции тика `20` Гц (`docs/architecture.md` §8).
//! Координирует подсистемы `pve`, `building`, `movement`, `drone`, `combat` и `vision` над `WorldState`.

use crate::building::{self, BaseGrid};
use crate::collisions;
use crate::combat::{self, HitAttribution, HitTarget, StaticDamageHit};
use crate::config::BalanceConfig;
use crate::drone;
use crate::economy::EconomyState;
use crate::movement;
use crate::orders;
use crate::pve;
use stratio_types::StaticTargetRef;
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
    let (hits, static_hits) = phase_combat(world, dt_sec, balance, events.as_deref_mut());
    phase_destructions(world, &hits, &static_hits, dt_sec, balance, events);
}

/// Детерминированный локальный шаг одной базы: пассивный доход Энергии, плавный ремонт и руины.
/// Переиспользуется и сервером (`phase_economy` на 20 Гц), и WASM-клиентом (`step_frame` на 60 FPS).
pub fn step_base_local(
    grid: &mut BaseGrid,
    economy: &mut EconomyState,
    dt_sec: f32,
    balance: &BalanceConfig,
) {
    let income = building::income_per_sec(grid, balance);
    let cap = building::energy_cap(grid, balance);
    economy.add_energy(income * dt_sec, cap);
    building::step_repairs(grid, dt_sec);
    building::step_ruins(grid, dt_sec);
}

/// Фаза 2: инкремент тика, очистка буферов боя, таймеры, щиты, доход, ремонты, руины, спавн Казарм и Аттракторы.
pub fn phase_economy(world: &mut WorldState, dt_sec: f32, balance: &BalanceConfig) {
    world.tick = world.tick.wrapping_add(1);
    world.combat.begin_tick();

    pve::step_attractors(
        &mut world.attractors,
        &world.bases,
        dt_sec,
        balance,
        &mut world.rng,
    );
    pve::step_crystals(
        &mut world.crystals,
        &world.bases,
        dt_sec,
        balance,
        &mut world.rng,
    );
    for base in world.bases.values_mut() {
        base.survival_sec += dt_sec;
        base.combat.shield.tick(dt_sec);
        base.combat.last_attacked_sec = (base.combat.last_attacked_sec + dt_sec).min(999.0);

        step_base_local(&mut base.grid, &mut base.economy, dt_sec, balance);
        drone::step_barracks_for_base(&mut world.drones, base, dt_sec, balance);
    }
}

/// Фаза 3: движение баз (Движки, гравитация колец, Гиперпрыжок, коллизии баз),
/// автовозврат отряда в `R_dock`, руление дронов, давление колец и единое разрешение коллизий юнитов.
pub fn phase_movement(world: &mut WorldState, dt_sec: f32, balance: &BalanceConfig) {
    movement::step_base_movements(
        &mut world.bases,
        &mut world.drones.items,
        &world.attractors.items,
        &world.crystals.items,
        &mut world.spatial,
        dt_sec,
        balance,
    );
    orders::step_dock_auto_return(
        &world.bases,
        &mut world.drones.items,
        &world.attractors.items,
        &world.crystals.items,
        balance,
    );
    drone::step_drones(
        &mut world.drones.items,
        &world.bases,
        &world.attractors.items,
        &world.crystals.items,
        &mut world.spatial,
        world.tick as f32 * dt_sec,
        dt_sec,
        balance,
    );
    drone::step_ring_pressure(&mut world.drones.items, &world.bases, dt_sec, balance);
    collisions::resolve_unit_collisions(
        &mut world.bases,
        &mut world.drones.items,
        &world.attractors.items,
        &mut world.crystals.items,
        &mut world.spatial,
        dt_sec,
        balance,
    );
}

/// Фаза 4: единый тик КД дронов + бой (`hitscan` и контактный `melee` по дронам и статичным целям).
/// Возвращает списки попаданий для передачи в `phase_destructions`.
pub fn phase_combat(
    world: &mut WorldState,
    dt_sec: f32,
    balance: &BalanceConfig,
    mut events: Option<&mut Vec<CoreEvent>>,
) -> (Vec<HitAttribution>, Vec<StaticDamageHit>) {
    for d in &mut world.drones.items {
        if d.hp > 0.0 {
            d.attack_cooldown_sec = (d.attack_cooldown_sec - dt_sec).max(0.0);
        }
    }

    let mut static_targets = crate::targeting::collect_static_targets(
        &world.bases,
        &world.attractors.items,
        &world.crystals.items,
        balance,
    );

    // Собираем сетки дронов и статичных целей один раз на всю фазу боя (`hitscan` + `melee`).
    world.spatial.drones.clear();
    for (idx, d) in world.drones.items.iter().enumerate() {
        if d.hp > 0.0 {
            world
                .spatial
                .drones
                .insert(idx, d.x, d.y, balance.drones.spec(d.kind).radius);
        }
    }
    world.spatial.statics.clear();
    for (idx, t) in static_targets.iter().enumerate() {
        world.spatial.statics.insert(idx, t.x, t.y, t.radius);
    }

    let (shots, mut hits, mut static_hits) = combat::step_hitscan(
        &mut world.bases,
        &mut world.drones.items,
        &mut static_targets,
        &world.spatial.drones,
        &world.spatial.statics,
        &mut world.spatial.stamp,
        &mut world.spatial.query_buf,
        dt_sec,
        balance,
        events.as_deref_mut(),
    );
    let (melee_events, melee_hits, melee_static_hits) = combat::step_melee(
        &world.bases,
        &mut world.drones.items,
        &mut static_targets,
        &world.spatial.drones,
        &world.spatial.statics,
        &mut world.spatial.stamp,
        &mut world.spatial.query_buf,
        balance,
        events,
    );
    hits.extend(melee_hits);
    static_hits.extend(melee_static_hits);
    apply_static_hits(world, &static_hits, &mut hits);

    world.combat.last_hitscan_shots = shots;
    world.combat.last_melee_hits = melee_events;
    (hits, static_hits)
}

/// Применяет урон от `hitscan` и `melee` по `StaticTargetRef` к `bases`, `attractors` и `crystals`.
fn apply_static_hits(
    world: &mut WorldState,
    static_hits: &[StaticDamageHit],
    hits: &mut Vec<HitAttribution>,
) {
    for hit in static_hits {
        match hit.target {
            StaticTargetRef::Building(ts) => {
                if let Some(base) = world.bases.get_mut(&ts.owner_id) {
                    let _ = base.grid.apply_damage(ts.slot, hit.damage);
                    base.combat.last_attacked_sec = 0.0;
                    hits.push(HitAttribution {
                        attacker_id: hit.attacker_id,
                        x: hit.x,
                        y: hit.y,
                        target: HitTarget::DamagedBuilding(ts),
                    });
                }
            }
            StaticTargetRef::Attractor(id) => {
                pve::apply_attractor_damage(
                    &mut world.attractors.items,
                    id,
                    hit.attacker_id,
                    hit.damage,
                );
            }
            StaticTargetRef::Crystal(id) => {
                pve::apply_crystal_damage(&mut world.crystals.items, id, hit.damage);
            }
        }
    }
}

/// Фаза 5: красный туман, единый конвейер разрушений (дроны, модули, Ядра, Аттракторы, кристаллы),
/// автосброс пустого отряда и деградация скрытых туманом приказов.
pub fn phase_destructions(
    world: &mut WorldState,
    hits: &[HitAttribution],
    static_hits: &[StaticDamageHit],
    dt_sec: f32,
    balance: &BalanceConfig,
    events: Option<&mut Vec<CoreEvent>>,
) {
    combat::step_red_fog(&mut world.combat.red_fog, hits, dt_sec, balance);
    world.combat.last_game_overs = combat::resolve_destructions(
        &mut world.bases,
        &mut world.drones,
        &mut world.attractors.items,
        &mut world.crystals.items,
        &mut world.combat.last_reward_bursts,
        hits,
        static_hits,
        balance,
        events,
    );

    orders::clear_empty_squad_orders(&world.drones, &mut world.bases);
    orders::degrade_hidden_orders(world, balance);
}
