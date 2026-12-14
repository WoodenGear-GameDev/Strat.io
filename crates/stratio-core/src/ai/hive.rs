//! Логика системных баз Улья в Кольце 1 (`docs/architecture.md` §9).
//! Все приказы отдаются строго через `GameCommand`: самооборона, страж баланса Кольца 1,
//! ремонт повреждённых модулей и платная достройка разрушенного состава.

use std::collections::{HashMap, HashSet};

use crate::building::{BuildingKind, SlotId};
use crate::combat::{self, TargetSlot};
use crate::config::BalanceConfig;
use crate::drone::{DroneKind, SquadOrder, SquadTarget};
use crate::economy;
use crate::world::{GameCommand, PlayerBase, WorldState, spawn};

/// Внешняя память системных Ульев (живёт внутри `AiState`, вне `WorldState`).
pub struct HiveState {
    /// Таймер следующей проверки ремонта и достройки для каждого живого `hive_id`.
    regrow_timers: HashMap<u32, f32>,
    tactic_timer_sec: f32,
    rng_seed: u64,
}

impl HiveState {
    pub fn new() -> Self {
        Self {
            regrow_timers: HashMap::new(),
            tactic_timer_sec: 0.0,
            rng_seed: 0x517C_C1B7_2722_0A95,
        }
    }
}

/// Выполняет один шаг всех живых Ульев и добавляет их команды в `commands`.
pub fn step(
    world: &WorldState,
    state: &mut HiveState,
    dt_sec: f32,
    balance: &BalanceConfig,
    commands: &mut Vec<(u32, GameCommand)>,
) {
    state
        .regrow_timers
        .retain(|id, _| world.bases().contains_key(id));

    let mut hive_ids: Vec<u32> = world
        .bases()
        .values()
        .filter(|b| b.is_hive())
        .map(|b| b.id)
        .collect();
    if hive_ids.is_empty() {
        return;
    }
    hive_ids.sort_unstable();

    // Определяем угрозу для каждого Улья один раз за тик.
    let mut threatened: HashSet<u32> = HashSet::new();
    for &hive_id in &hive_ids {
        let Some(hive) = world.bases().get(&hive_id) else {
            continue;
        };
        if is_under_threat(world, hive, balance) {
            threatened.insert(hive_id);
        }
    }

    // 1. Тактический шаг (раз в `tactic_interval_sec`): самооборона атакуемых Ульев + страж Кольца 1.
    state.tactic_timer_sec -= dt_sec;
    if state.tactic_timer_sec <= 0.0 {
        state.tactic_timer_sec = balance.pve.hive.tactic_interval_sec;
        for &hive_id in &hive_ids {
            if threatened.contains(&hive_id)
                && let Some(hive) = world.bases().get(&hive_id)
            {
                step_self_defense(world, hive, balance, commands);
            }
        }
        step_ring1_guardian(world, &hive_ids, &threatened, balance, commands);
    }

    // 2. Ремонт и достройка вне опасности (раз в `regrow_interval_sec` ± `regrow_jitter_sec`, за реальную энергию).
    for &hive_id in &hive_ids {
        if threatened.contains(&hive_id) {
            continue;
        }
        let timer = state
            .regrow_timers
            .entry(hive_id)
            .or_insert(balance.pve.hive.regrow_interval_sec);
        *timer -= dt_sec;
        if *timer > 0.0 {
            continue;
        }
        let jitter = (spawn::next_unit_f32(&mut state.rng_seed) - 0.5)
            * 2.0
            * balance.pve.hive.regrow_jitter_sec;
        *timer = (balance.pve.hive.regrow_interval_sec + jitter).max(0.5);

        if let Some(hive) = world.bases().get(&hive_id) {
            step_repair_and_regrow(hive, &mut state.rng_seed, balance, commands);
        }
    }
}

/// Проверяет, находится ли Улей под угрозой: урон за последние `combat_pause_sec` (`8` с)
/// либо вражеские дроны / вражеские базы без щита в радиусе `aggro_range` (`650` px).
fn is_under_threat(world: &WorldState, hive: &PlayerBase, balance: &BalanceConfig) -> bool {
    let cfg = &balance.pve.hive;
    if hive.last_attacked_sec < cfg.combat_pause_sec {
        return true;
    }
    if find_nearby_enemy_drone(world, hive, cfg.aggro_range).is_some() {
        return true;
    }
    find_nearby_enemy_module(world, hive, cfg.aggro_range, balance).is_some()
}

/// Приоритет №1: отбивает турель-дроп (фокус + атака ближайшего вражеского модуля) или ближайших вражеских дронов.
fn step_self_defense(
    world: &WorldState,
    hive: &PlayerBase,
    balance: &BalanceConfig,
    commands: &mut Vec<(u32, GameCommand)>,
) {
    let aggro = balance.pve.hive.aggro_range;
    if let Some((target_id, slot)) =
        find_nearby_enemy_module(world, hive, aggro, balance)
    {
        if hive.manual_focus != Some(TargetSlot { owner_id: target_id, slot }) {
            commands.push((
                hive.id,
                GameCommand::SetFocus {
                    target_player_id: target_id,
                    slot,
                },
            ));
        }
        let already_on_target = matches!(
            hive.squad_order,
            SquadOrder::Active {
                target: SquadTarget::Entity {
                    target_player_id,
                    slot: cur_slot,
                    ..
                },
                ..
            } if target_player_id == target_id && cur_slot == slot
        );
        if !already_on_target {
            commands.push((
                hive.id,
                GameCommand::SquadOrderEntity {
                    target_player_id: target_id,
                    slot,
                },
            ));
        }
        return;
    }

    if let Some((dx, dy)) = find_nearby_enemy_drone(world, hive, aggro) {
        commands.push((hive.id, GameCommand::SquadOrderPoint { x: dx, y: dy }));
    }
}

/// Приоритет №2: на каждого «жадного» игрока Lv1 в Кольце 1 (`> greedy_lv1_gen_limit` генераторов,
/// игнорируя спавн-щит) назначает ровно 1 ближайший свободный Улей; лишние волны немедленно отзывает.
fn step_ring1_guardian(
    world: &WorldState,
    hive_ids: &[u32],
    threatened: &HashSet<u32>,
    balance: &BalanceConfig,
    commands: &mut Vec<(u32, GameCommand)>,
) {
    let cfg = &balance.pve.hive;
    let mut violators: Vec<&PlayerBase> = world
        .bases()
        .values()
        .filter(|b| {
            !b.is_hive()
                && b.grid.hq_level() == 1
                && b.x.hypot(b.y) <= balance.world.ring1_radius
                && b.grid.count_kind(BuildingKind::Generator) > cfg.greedy_lv1_gen_limit
        })
        .collect();
    violators.sort_by_key(|b| b.id);

    let mut assigned_hives: HashSet<u32> = HashSet::new();
    for violator in violators {
        let best_hive = hive_ids
            .iter()
            .filter(|id| !threatened.contains(id) && !assigned_hives.contains(id))
            .filter_map(|id| world.bases().get(id))
            .min_by(|a, b| {
                let da = (a.x - violator.x).hypot(a.y - violator.y);
                let db = (b.x - violator.x).hypot(b.y - violator.y);
                da.total_cmp(&db)
            });

        let Some(hive) = best_hive else {
            break;
        };
        assigned_hives.insert(hive.id);

        let drone_count = world.drones().iter().filter(|d| d.owner_id == hive.id).count();
        if drone_count < cfg.wave_size {
            continue;
        }
        let already_raiding = matches!(
            hive.squad_order,
            SquadOrder::Active {
                target: SquadTarget::Entity { target_player_id, .. },
                ..
            } if target_player_id == violator.id
        );
        if already_raiding {
            continue;
        }
        if let Some(gen_slot) = closest_generator_slot(violator, hive.x, hive.y, balance.world.hex_size)
        {
            commands.push((
                hive.id,
                GameCommand::SquadOrderEntity {
                    target_player_id: violator.id,
                    slot: gen_slot,
                },
            ));
        }
    }

    // Свободные Ульи без назначенного нарушителя немедленно отзывают отряд домой.
    for &hive_id in hive_ids {
        if threatened.contains(&hive_id) || assigned_hives.contains(&hive_id) {
            continue;
        }
        if let Some(hive) = world.bases().get(&hive_id)
            && !matches!(hive.squad_order, SquadOrder::None)
        {
            commands.push((hive_id, GameCommand::SquadRecallHome));
        }
    }
}

/// Приоритет №3: вне опасности чинит самый повреждённый модуль (`< 85%` HP, Ядро — первым)
/// и достраивает не более одного недостающего модуля за шаг в строгом порядке: Турель → Казарма → Генератор.
fn step_repair_and_regrow(
    hive: &PlayerBase,
    rng_seed: &mut u64,
    balance: &BalanceConfig,
    commands: &mut Vec<(u32, GameCommand)>,
) {
    // 1. Ремонт повреждённого здания `< 85%` HP (Ядро имеет высший приоритет).
    let mut repair_target: Option<(SlotId, bool, f32)> = None;
    for (&slot, b) in hive.grid.buildings() {
        if b.repair.is_some() || b.max_hp <= 0.0 {
            continue;
        }
        let ratio = b.hp / b.max_hp;
        if ratio >= balance.pve.hive.repair_hp_threshold {
            continue;
        }
        let is_hq = b.kind == BuildingKind::Hq;
        let better = match repair_target {
            None => true,
            Some((_, prev_hq, prev_ratio)) => (is_hq && !prev_hq) || (is_hq == prev_hq && ratio < prev_ratio),
        };
        if better {
            repair_target = Some((slot, is_hq, ratio));
        }
    }
    if let Some((slot, _, _)) = repair_target {
        commands.push((hive.id, GameCommand::Repair { slot }));
    }

    // 2. Достройка/апгрейд (не больше 1 действия за шаг; при нехватке энергии — ждём).
    let cfg = &balance.pve.hive;
    if hive.grid.count_kind(BuildingKind::Turret) < cfg.target_turrets {
        let cost = economy::build_cost(&hive.grid, BuildingKind::Turret, balance);
        if hive.economy.can_afford(cost)
            && let Some(slot) = spawn::pick_outer_turret_slot(&hive.grid, balance.world.hex_size)
        {
            commands.push((
                hive.id,
                GameCommand::Build {
                    slot,
                    kind: BuildingKind::Turret,
                },
            ));
        }
        return;
    }

    let barracks: Vec<(SlotId, u8, DroneKind)> = hive
        .grid
        .buildings()
        .iter()
        .filter_map(|(&slot, b)| {
            let (_, drone) = b.barracks_info()?;
            Some((slot, b.level, drone))
        })
        .collect();

    // Сначала апгрейдим Казармы `Lv1 -> Lv2` (Стрелки открываются только с `Lv2`),
    // и только среди `Lv2+` переключаем одну на Стрелков, чтобы не было дедлока.
    if let Some(&(slot, _, _)) = barracks.iter().find(|(_, lv, _)| *lv < 2) {
        let cost = economy::upgrade_cost(BuildingKind::Barracks, 2, balance);
        if hive.economy.can_afford(cost) {
            commands.push((hive.id, GameCommand::Upgrade { slot }));
        }
        return;
    }
    if barracks.len() >= 2
        && !barracks.iter().any(|(_, _, k)| *k == DroneKind::Shooter)
        && let Some(&(slot, _, _)) = barracks.iter().find(|(_, lv, _)| *lv >= 2)
    {
        commands.push((
            hive.id,
            GameCommand::SetBarracksMode {
                slot,
                paused: false,
                drone_kind: DroneKind::Shooter,
            },
        ));
        return;
    }
    if barracks.len() < cfg.target_barracks {
        let cost = economy::build_cost(&hive.grid, BuildingKind::Barracks, balance);
        if hive.economy.can_afford(cost)
            && let Some(slot) = spawn::pick_random_full_slot(&hive.grid, BuildingKind::Barracks, rng_seed)
        {
            commands.push((
                hive.id,
                GameCommand::Build {
                    slot,
                    kind: BuildingKind::Barracks,
                },
            ));
        }
        return;
    }

    let lv1_gen = hive
        .grid
        .buildings()
        .iter()
        .find(|(_, b)| b.kind == BuildingKind::Generator && b.level < 2)
        .map(|(&slot, _)| slot);
    if let Some(slot) = lv1_gen {
        let cost = economy::upgrade_cost(BuildingKind::Generator, 2, balance);
        if hive.economy.can_afford(cost) {
            commands.push((hive.id, GameCommand::Upgrade { slot }));
        }
        return;
    }
    if hive.grid.count_kind(BuildingKind::Generator) < cfg.target_generators {
        let cost = economy::build_cost(&hive.grid, BuildingKind::Generator, balance);
        if hive.economy.can_afford(cost)
            && let Some(slot) = spawn::pick_random_generator_slot(&hive.grid, rng_seed)
        {
            commands.push((
                hive.id,
                GameCommand::Build {
                    slot,
                    kind: BuildingKind::Generator,
                },
            ));
        }
    }
}

fn find_nearby_enemy_drone(
    world: &WorldState,
    hive: &PlayerBase,
    aggro_range: f32,
) -> Option<(f32, f32)> {
    let mut best: Option<(f32, f32, f32)> = None;
    for d in world.drones() {
        if world.bases().get(&d.owner_id).is_none_or(|b| b.is_hive()) {
            continue;
        }
        let dist = (d.x - hive.x).hypot(d.y - hive.y);
        if dist <= aggro_range && best.is_none_or(|(_, _, prev)| dist < prev) {
            best = Some((d.x, d.y, dist));
        }
    }
    best.map(|(x, y, _)| (x, y))
}

fn find_nearby_enemy_module(
    world: &WorldState,
    hive: &PlayerBase,
    aggro_range: f32,
    balance: &BalanceConfig,
) -> Option<(u32, SlotId)> {
    let hex_size = balance.world.hex_size;
    let hive_cfg = &balance.pve.hive;
    let mut best: Option<(u32, SlotId, f32)> = None;
    for other in world.bases().values() {
        if other.is_hive() || other.has_shield() {
            continue;
        }
        if (other.x - hive.x).hypot(other.y - hive.y) > aggro_range + hive_cfg.aggro_base_pad_px {
            continue;
        }
        for (&slot, b) in other.grid.buildings() {
            let (bx, by) = combat::building_world_pos(other, slot, hex_size);
            let dist = (bx - hive.x).hypot(by - hive.y);
            if dist > aggro_range {
                continue;
            }
            let score = if b.kind == BuildingKind::Turret {
                dist - hive_cfg.turret_priority_bias_px
            } else {
                dist
            };
            if best.is_none_or(|(_, _, prev)| score < prev) {
                best = Some((other.id, slot, score));
            }
        }
    }
    best.map(|(id, slot, _)| (id, slot))
}

fn closest_generator_slot(
    target: &PlayerBase,
    from_x: f32,
    from_y: f32,
    hex_size: f32,
) -> Option<SlotId> {
    target
        .grid
        .buildings()
        .iter()
        .filter(|(_, b)| b.kind == BuildingKind::Generator)
        .min_by(|(sa, _), (sb, _)| {
            let (ax, ay) = combat::building_world_pos(target, **sa, hex_size);
            let (bx, by) = combat::building_world_pos(target, **sb, hex_size);
            (ax - from_x)
                .hypot(ay - from_y)
                .total_cmp(&(bx - from_x).hypot(by - from_y))
        })
        .map(|(&slot, _)| slot)
}
