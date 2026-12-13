//! Макро-развитие базы PvP-бота: боевой резерв энергии, пауза/адаптация Казарм, ремонт,
//! ворота апгрейда Ядра, безлимитная утилити-стройка (duty cycle, ROI Движков, поясная раскладка)
//! и осознанная продажа (`Sell`) при нехватке слотов.

use crate::building::{self, BaseGrid, BuildingKind, SlotId};
use crate::config::{BalanceConfig, BotArchetypeConfig};
use crate::drone::DroneKind;
use crate::economy;
use crate::grid::{self, ALL_RHOMBUSES, AxialCoord};
use crate::movement;
use crate::world::{GameCommand, PlayerBase};

use super::{BotMemory, BuildTool};

/// Выбирает до одной макро-команды по базе за цикл (либо `None`, если сейчас делать нечего).
/// Возвращает `(GameCommand, Option<BuildTool>)`, где `Some(tool)` включает паузу инструмента стройки.
pub fn pick_base_action(
    base: &PlayerBase,
    mem: &mut BotMemory,
    arch: &BotArchetypeConfig,
    balance: &BalanceConfig,
) -> Option<(GameCommand, Option<BuildTool>)> {
    let in_combat = base.last_attacked_sec < balance.pve.hive.combat_pause_sec;
    let reserve = compute_energy_reserve(base, arch, in_combat, balance);
    let spendable = (base.economy.energy - reserve).max(0.0);

    // 1. Пауза / снятие с паузы Казарм, чтобы в бою турели не оставались без энергии.
    if let Some(cmd) = pick_barracks_pause(base, reserve, in_combat, balance) {
        return Some((cmd, None));
    }

    // 2. Ремонт повреждённых зданий (в бою только Ядро, Узлы и при высоком `preservation` — Турели).
    if let Some(cmd) = pick_repair_action(base, arch, spendable, in_combat, balance) {
        return Some((cmd, None));
    }

    // 3. Апгрейд Ядра (`Lv1 -> Lv2 -> Lv3`) при прохождении ворот размера базы.
    if let Some(cmd) = pick_hq_upgrade(base, arch, spendable, balance) {
        return Some((cmd, Some(BuildTool::Upgrade)));
    }

    // 4. Периодическая адаптация состава дронов в Казармах (`barracks_adapt_interval_sec`).
    if mem.barracks_adapt_timer_sec <= 0.0 {
        mem.barracks_adapt_timer_sec = balance.ai.base_build.barracks_adapt_interval_sec;
        if let Some(cmd) = pick_barracks_drone_mode(base, arch) {
            return Some((cmd, None));
        }
    }

    // 5. Утилити-выбор лучшей постройки или апгрейда (без жёстких потолков) + `Sell` при переполнении.
    pick_utility_build_or_upgrade(base, arch, spendable, in_combat, balance)
}

/// Вычисляет боевой резерв энергии под огонь турелей (в раннем старте вне боя равен `0`).
fn compute_energy_reserve(
    base: &PlayerBase,
    arch: &BotArchetypeConfig,
    in_combat: bool,
    balance: &BalanceConfig,
) -> f32 {
    let cfg = &balance.ai.base_build;
    if !in_combat && base.grid.buildings().len() < cfg.early_no_reserve_buildings {
        return 0.0;
    }

    let mut turret_eps = 0.0_f32;
    for b in base.grid.buildings().values() {
        if b.kind == BuildingKind::Turret {
            let stats = balance.combat.turret_level_stats(b.turret_mode, b.level);
            turret_eps += stats.shot_cost * stats.fire_rate;
        }
    }
    if turret_eps <= 0.0 {
        return 0.0;
    }

    let cap = economy::energy_cap(&base.grid, balance);
    let cap_ratio = if base.grid.hq_level() <= 1 {
        cfg.lv1_reserve_cap_ratio
    } else {
        cfg.lv23_reserve_cap_ratio
    };
    let sec = if in_combat {
        arch.role.turret_reserve_sec
    } else {
        arch.role.turret_reserve_sec * cfg.idle_reserve_mult
    };
    (turret_eps * sec).min(cap * cap_ratio)
}

/// Ставит Казармы на паузу при боевом голоде турелей и возвращает в работу с гистерезисом.
fn pick_barracks_pause(
    base: &PlayerBase,
    reserve: f32,
    in_combat: bool,
    balance: &BalanceConfig,
) -> Option<GameCommand> {
    let has_turrets = base.grid.count_kind(BuildingKind::Turret) > 0;
    if in_combat && has_turrets && base.economy.energy < reserve {
        let active = base
            .grid
            .buildings()
            .iter()
            .find(|(_, b)| b.kind == BuildingKind::Barracks && !b.barracks_paused);
        if let Some((&slot, b)) = active {
            return Some(GameCommand::SetBarracksMode {
                slot,
                paused: true,
                drone_kind: b.barracks_drone,
            });
        }
    }

    let resume_at = reserve + balance.ai.base_build.barracks_resume_buffer;
    if !in_combat || base.economy.energy > resume_at {
        let paused = base
            .grid
            .buildings()
            .iter()
            .find(|(_, b)| b.kind == BuildingKind::Barracks && b.barracks_paused);
        if let Some((&slot, b)) = paused {
            return Some(GameCommand::SetBarracksMode {
                slot,
                paused: false,
                drone_kind: b.barracks_drone,
            });
        }
    }
    None
}

/// Выбирает самое приоритетное повреждённое здание для ремонта (`Repair`).
fn pick_repair_action(
    base: &PlayerBase,
    arch: &BotArchetypeConfig,
    spendable: f32,
    in_combat: bool,
    balance: &BalanceConfig,
) -> Option<GameCommand> {
    let pres = arch.character.preservation;
    if pres <= 0.05 || spendable <= 1.0 {
        return None;
    }
    let hp_threshold = 0.45 + 0.43 * pres;
    let mut best: Option<(SlotId, f32)> = None;

    for (&slot, b) in base.grid.buildings() {
        if b.repair.is_some() || b.max_hp <= 0.0 {
            continue;
        }
        let ratio = b.hp / b.max_hp;
        if ratio >= hp_threshold {
            continue;
        }
        if in_combat {
            match b.kind {
                BuildingKind::Hq | BuildingKind::Node => {}
                BuildingKind::Turret if pres >= 0.40 => {}
                _ => continue,
            }
        }
        let repair_cost = (b.max_hp - b.hp) * balance.economy.repair_energy_per_hp;
        if b.kind != BuildingKind::Hq && spendable < repair_cost * 0.45 {
            continue;
        }
        let kind_weight = match b.kind {
            BuildingKind::Hq => 5.0,
            BuildingKind::Node => 3.5,
            BuildingKind::Turret => 2.0 + pres,
            BuildingKind::Barracks => 1.5,
            _ => 1.0,
        };
        let score = kind_weight * (1.0 - ratio);
        if best.is_none_or(|(_, prev)| score > prev) {
            best = Some((slot, score));
        }
    }
    best.map(|(slot, _)| GameCommand::Repair { slot })
}

/// Проверяет ворота числа зданий и апгрейдит Ядро (`Lv1 -> Lv2 -> Lv3`).
fn pick_hq_upgrade(
    base: &PlayerBase,
    arch: &BotArchetypeConfig,
    spendable: f32,
    balance: &BalanceConfig,
) -> Option<GameCommand> {
    let hq_lv = base.grid.hq_level();
    if hq_lv >= 3 {
        return None;
    }
    let hq_slot = SlotId::Full(AxialCoord { q: 0, r: 0 });
    if !building::can_upgrade(&base.grid, hq_slot) {
        return None;
    }
    let rush = arch.character.tech_rush;
    let min_buildings = if hq_lv == 1 {
        (6.0 - 4.0 * rush).round() as usize
    } else {
        (10.0 - 6.0 * rush).round() as usize
    };
    if base.grid.buildings().len() < min_buildings {
        return None;
    }
    let cost = economy::upgrade_cost(BuildingKind::Hq, hq_lv + 1, balance);
    if spendable >= cost.energy && base.economy.essence >= cost.essence {
        Some(GameCommand::Upgrade { slot: hq_slot })
    } else {
        None
    }
}

/// Подгоняет типы дронов в Казармах под `arch.role.army_mix` (сортировка `Lv1 -> Lv3`).
fn pick_barracks_drone_mode(
    base: &PlayerBase,
    arch: &BotArchetypeConfig,
) -> Option<GameCommand> {
    let mut barracks: Vec<(SlotId, u8, DroneKind, bool)> = base
        .grid
        .buildings()
        .iter()
        .filter(|(_, b)| b.kind == BuildingKind::Barracks)
        .map(|(&s, b)| (s, b.level, b.barracks_drone, b.barracks_paused))
        .collect();
    if barracks.is_empty() {
        return None;
    }
    barracks.sort_by_key(|(_, lv, _, _)| *lv);

    let mut target_mix = arch.role.army_mix;
    // На Lv1 при наличии Казармы Lv2 делаем сильный уклон в Стрелков.
    if base.grid.hq_level() == 1 && barracks.iter().any(|(_, lv, _, _)| *lv >= 2) {
        target_mix = [0.25, 0.75, 0.0];
    }

    let total = barracks.len() as f32;
    let mut assigned = [0.0_f32; 3];
    for &(slot, lv, cur_kind, paused) in &barracks {
        let mut best_kind = DroneKind::Raider;
        let mut best_deficit = f32::NEG_INFINITY;
        let options = [
            (DroneKind::Raider, 0, 1u8),
            (DroneKind::Shooter, 1, 2u8),
            (DroneKind::Titan, 2, 3u8),
        ];
        for (kind, idx, min_lv) in options {
            if lv < min_lv {
                continue;
            }
            let deficit = target_mix[idx] - (assigned[idx] / total);
            if deficit > best_deficit {
                best_deficit = deficit;
                best_kind = kind;
            }
        }
        let chosen_idx = match best_kind {
            DroneKind::Raider => 0,
            DroneKind::Shooter => 1,
            DroneKind::Titan => 2,
        };
        assigned[chosen_idx] += 1.0;
        if best_kind != cur_kind {
            return Some(GameCommand::SetBarracksMode {
                slot,
                paused,
                drone_kind: best_kind,
            });
        }
    }
    None
}

/// Утилити-выбор лучшей постройки или апгрейда (плюс `Sell`, если сетка переполнена).
fn pick_utility_build_or_upgrade(
    base: &PlayerBase,
    arch: &BotArchetypeConfig,
    spendable: f32,
    in_combat: bool,
    balance: &BalanceConfig,
) -> Option<(GameCommand, Option<BuildTool>)> {
    let cfg = &balance.ai.base_build;
    let ch = &arch.character;
    let hq_lv = base.grid.hq_level();
    let cap = economy::energy_cap(&base.grid, balance).max(1.0);
    let energy_ratio = base.economy.energy / cap;

    let gen_count = base.grid.count_kind(BuildingKind::Generator);
    let turret_count = base.grid.count_kind(BuildingKind::Turret);
    let barracks_count = base.grid.count_kind(BuildingKind::Barracks);
    let engine_count = base.grid.count_kind(BuildingKind::Engine);
    let combat_count = turret_count + barracks_count;

    // Реалистичный энергобаланс (`duty cycle`).
    let income = economy::income_per_sec(&base.grid, balance);
    let expected_drain = estimate_energy_drain(base, balance);
    let target_income = expected_drain * (1.05 + 0.35 * ch.greed);

    // Резерв Эссенции под апгрейд Ядра для `tech_rush >= 0.65`.
    let saving_for_hq = if hq_lv < 3 && ch.tech_rush >= cfg.hq_essence_reserve_tech_rush {
        let next_hq = economy::upgrade_cost(BuildingKind::Hq, hq_lv + 1, balance);
        base.economy.essence >= next_hq.essence * cfg.hq_essence_reserve_ratio
    } else {
        false
    };

    let mut best: Option<(f32, GameCommand, BuildTool)> = None;
    let mut consider = |score: f32, cmd: GameCommand, tool: BuildTool| {
        if score > 0.0 && best.as_ref().is_none_or(|(prev, _, _)| score > *prev) {
            best = Some((score, cmd, tool));
        }
    };

    // --- A. Генератор (на Lv1 в Кольце 1 строго `<= greedy_lv1_gen_limit = 3`) ---
    let in_ring1 = base.x.hypot(base.y) <= balance.world.ring1_radius;
    let lv1_gen_blocked = hq_lv == 1 && in_ring1 && gen_count >= balance.pve.hive.greedy_lv1_gen_limit;
    let gen_cost = economy::build_cost(&base.grid, BuildingKind::Generator, balance);
    if !lv1_gen_blocked && (!in_combat && energy_ratio < 0.80 || income < target_income) {
        if spendable >= gen_cost.energy
            && let Some(slot) = pick_packed_generator_slot(&base.grid, balance.world.hex_size)
        {
            let score = if hq_lv == 1 && gen_count < balance.pve.hive.greedy_lv1_gen_limit {
                4.0
            } else if income < target_income {
                (1.5 + ch.greed) * ((target_income - income) / target_income.max(1.0) + 0.4)
            } else {
                0.0
            };
            consider(
                score,
                GameCommand::Build {
                    slot,
                    kind: BuildingKind::Generator,
                },
                BuildTool::Generator,
            );
        }
    }

    // --- B. Турель и Казарма (по целевой доле `arch.role.turret_share`) ---
    let cur_turret_share = if combat_count > 0 {
        turret_count as f32 / combat_count as f32
    } else {
        0.5
    };
    let turret_cost = economy::build_cost(&base.grid, BuildingKind::Turret, balance);
    if spendable >= turret_cost.energy
        && let Some(slot) = pick_outer_turret_slot(&base.grid, balance.world.hex_size)
    {
        let deficit = (arch.role.turret_share - cur_turret_share).max(0.0);
        let combat_boost = if in_combat { 1.2 } else { 0.0 };
        let base_need = if turret_count == 0 { 2.2 } else { 0.8 };
        let score = base_need + deficit * 2.5 + combat_boost + ch.preservation * 0.6;
        consider(
            score,
            GameCommand::Build {
                slot,
                kind: BuildingKind::Turret,
            },
            BuildTool::Turret,
        );
    }

    let barracks_cost = economy::build_cost(&base.grid, BuildingKind::Barracks, balance);
    if spendable >= barracks_cost.energy
        && let Some(slot) = pick_mid_ring_slot(&base.grid, BuildingKind::Barracks, balance.world.hex_size)
    {
        let deficit = ((1.0 - arch.role.turret_share) - (1.0 - cur_turret_share)).max(0.0);
        let base_need = if barracks_count == 0 { 2.4 } else { 0.8 };
        let score = base_need + deficit * 2.5 + ch.expand_drive * 0.6 + ch.aggression * 0.4;
        consider(
            score,
            GameCommand::Build {
                slot,
                kind: BuildingKind::Barracks,
            },
            BuildTool::Barracks,
        );
    }

    // --- C. Узел (строго с Ядра Lv3, `docs/architecture.md` §6) ---
    let free_full_hexes = count_free_full_hexes(&base.grid);
    if hq_lv >= 3 && !saving_for_hq && free_full_hexes <= 4 {
        let node_cost = economy::build_cost(&base.grid, BuildingKind::Node, balance);
        if spendable >= node_cost.energy
            && base.economy.essence >= node_cost.essence
            && let Some(slot) = pick_outer_node_slot(&base.grid, balance.world.hex_size)
        {
            let scarcity = (5 - free_full_hexes) as f32 * 0.7;
            let score = (1.2 + scarcity) * (0.5 + ch.expand_drive);
            consider(
                score,
                GameCommand::Build {
                    slot,
                    kind: BuildingKind::Node,
                },
                BuildTool::Node,
            );
        }
    }

    // --- D. Движок (с Ядра Lv2+, ворота размера базы и ROI тяги) ---
    let cur_speed = movement::base_move_speed(&base.grid, balance);
    let target_speed = arch.role.target_speed;
    if hq_lv >= 2
        && !saving_for_hq
        && target_speed > 0.0
        && ch.mobility_drive > 0.0
        && combat_count >= cfg.engine_min_combat_modules
        && engine_count * cfg.engine_per_combat_modules < combat_count
        && cur_speed < target_speed * cfg.engine_build_speed_ratio
    {
        let eng_cost = economy::build_cost(&base.grid, BuildingKind::Engine, balance);
        if spendable >= eng_cost.energy
            && base.economy.essence >= eng_cost.essence
            && let Some(slot) = pick_inner_slot(&base.grid, BuildingKind::Engine, balance.world.hex_size)
        {
            let speed_gap = (target_speed - cur_speed) / target_speed;
            let hex_penalty = if free_full_hexes <= 3 { 0.5 } else { 1.0 };
            let score = (1.2 + speed_gap * 2.0) * ch.mobility_drive * hex_penalty;
            consider(
                score,
                GameCommand::Build {
                    slot,
                    kind: BuildingKind::Engine,
                },
                BuildTool::Engine,
            );
        }
    }

    // --- E. Апгрейды существующих модулей («вширь vs вглубь» + ранний анлок Стрелков/Титанов) ---
    let has_lv2_barracks = base
        .grid
        .buildings()
        .values()
        .any(|b| b.kind == BuildingKind::Barracks && b.level >= 2);
    let has_lv3_barracks = base
        .grid
        .buildings()
        .values()
        .any(|b| b.kind == BuildingKind::Barracks && b.level >= 3);

    for (&slot, b) in base.grid.buildings() {
        if b.kind == BuildingKind::Hq || !building::can_upgrade(&base.grid, slot) {
            continue;
        }
        if b.kind == BuildingKind::Engine
            && (saving_for_hq || target_speed <= 0.0 || cur_speed >= target_speed * cfg.engine_upgrade_speed_ratio)
        {
            continue;
        }
        let cost = economy::upgrade_cost(b.kind, b.level + 1, balance);
        if spendable < cost.energy || base.economy.essence < cost.essence {
            continue;
        }
        let mut score = 0.9 + ch.upgrade_drive * 1.4;
        if b.kind == BuildingKind::Barracks && b.level == 1 && !has_lv2_barracks && gen_count >= 3 {
            // Ранний анлок Стрелков на Lv1.
            score += 2.6;
        } else if b.kind == BuildingKind::Barracks && b.level == 2 && hq_lv >= 3 && !has_lv3_barracks {
            // Ранний анлок Титанов на Lv3.
            score += 2.8;
        } else if b.kind == BuildingKind::Turret && in_combat {
            score += 1.3;
        } else if b.kind == BuildingKind::Generator && income < target_income {
            score += 1.0 + ch.greed * 0.6;
        }
        consider(score, GameCommand::Upgrade { slot }, BuildTool::Upgrade);
    }

    if let Some((_, cmd, tool)) = best {
        return Some((cmd, Some(tool)));
    }

    // --- F. Осознанная продажа (`Sell`): если сетка забита, а нужен критичный слот ---
    if free_full_hexes == 0
        && let Some(slot) = pick_least_valuable_sell_slot(&base.grid)
    {
        return Some((GameCommand::Sell { slot }, None));
    }

    None
}

/// Оценивает ожидаемое потребление энергии в секунду по реалистичному `duty cycle`.
fn estimate_energy_drain(base: &PlayerBase, balance: &BalanceConfig) -> f32 {
    let cfg = &balance.ai.base_build;
    let mut drain = 0.0_f32;
    for b in base.grid.buildings().values() {
        match b.kind {
            BuildingKind::Turret => {
                let stats = balance.combat.turret_level_stats(b.turret_mode, b.level);
                drain += stats.shot_cost * stats.fire_rate * cfg.turret_duty_cycle;
            }
            BuildingKind::Barracks if !b.barracks_paused => {
                let b_spec = balance.buildings.level(BuildingKind::Barracks, b.level);
                let d_spec = balance.drones.spec(b.barracks_drone);
                let interval = (b_spec.spawn_interval_sec * d_spec.spawn_interval_mult).max(0.2);
                drain += (d_spec.cost / interval) * cfg.barracks_duty_cycle;
            }
            _ => {}
        }
    }
    drain
}

/// Уплотняет Генераторы по `3` ромба в ближний к Ядру гекс, чтобы не занимать целые гексы.
fn pick_packed_generator_slot(grid: &BaseGrid, hex_size: f32) -> Option<SlotId> {
    let mut best: Option<(SlotId, f32)> = None;
    for &coord in grid.open_hexes() {
        let (x, y) = grid::axial_to_pixel(coord, hex_size);
        let dist_hq = x.hypot(y);
        let existing_in_hex = ALL_RHOMBUSES
            .iter()
            .filter(|&&rh| grid.has_building(SlotId::Rhombus(coord, rh)))
            .count() as f32;
        for rh in ALL_RHOMBUSES {
            let slot = SlotId::Rhombus(coord, rh);
            if !building::can_place(grid, slot, BuildingKind::Generator) {
                continue;
            }
            // Бонус за подселение к уже стоящим в этом гексе генераторам + близость к Ядру.
            let score = existing_in_hex * 120.0 - dist_hq;
            if best.is_none_or(|(_, prev)| score > prev) {
                best = Some((slot, score));
            }
        }
    }
    best.map(|(s, _)| s)
}

/// Ставит Турели на внешний периметр базы с разносом от уже стоящих Турелей.
fn pick_outer_turret_slot(grid: &BaseGrid, hex_size: f32) -> Option<SlotId> {
    let existing: Vec<(f32, f32)> = grid
        .buildings()
        .iter()
        .filter(|(_, b)| b.kind == BuildingKind::Turret)
        .map(|(&s, _)| grid::axial_to_pixel(s.coord(), hex_size))
        .collect();
    pick_spaced_outer_slot(grid, BuildingKind::Turret, &existing, hex_size)
}

/// Ставит Узлы на внешние гексы с разносом от других Узлов.
fn pick_outer_node_slot(grid: &BaseGrid, hex_size: f32) -> Option<SlotId> {
    let existing: Vec<(f32, f32)> = grid
        .buildings()
        .iter()
        .filter(|(_, b)| b.kind == BuildingKind::Node)
        .map(|(&s, _)| grid::axial_to_pixel(s.coord(), hex_size))
        .collect();
    pick_spaced_outer_slot(grid, BuildingKind::Node, &existing, hex_size)
}

fn pick_spaced_outer_slot(
    grid: &BaseGrid,
    kind: BuildingKind,
    existing: &[(f32, f32)],
    hex_size: f32,
) -> Option<SlotId> {
    let mut best: Option<(SlotId, f32)> = None;
    for &coord in grid.open_hexes() {
        let slot = SlotId::Full(coord);
        if !building::can_place(grid, slot, kind) {
            continue;
        }
        let (x, y) = grid::axial_to_pixel(coord, hex_size);
        let min_other = if existing.is_empty() {
            0.0
        } else {
            existing
                .iter()
                .map(|&(ox, oy)| (x - ox).hypot(y - oy))
                .fold(f32::INFINITY, f32::min)
        };
        let score = x.hypot(y) + min_other;
        if best.is_none_or(|(_, prev)| score > prev) {
            best = Some((slot, score));
        }
    }
    best.map(|(s, _)| s)
}

/// Внутреннее защищённое кольцо ближе к Ядру (для Движков).
fn pick_inner_slot(grid: &BaseGrid, kind: BuildingKind, hex_size: f32) -> Option<SlotId> {
    let mut best: Option<(SlotId, f32)> = None;
    for &coord in grid.open_hexes() {
        let slot = SlotId::Full(coord);
        if !building::can_place(grid, slot, kind) {
            continue;
        }
        let (x, y) = grid::axial_to_pixel(coord, hex_size);
        let dist = x.hypot(y);
        if best.is_none_or(|(_, prev)| dist < prev) {
            best = Some((slot, dist));
        }
    }
    best.map(|(s, _)| s)
}

/// Средний пояс базы (для Казарм): ближе к внутреннему кольцу, но не занимая край периметра.
fn pick_mid_ring_slot(grid: &BaseGrid, kind: BuildingKind, hex_size: f32) -> Option<SlotId> {
    let ideal_r = hex_size * 2.2;
    let mut best: Option<(SlotId, f32)> = None;
    for &coord in grid.open_hexes() {
        let slot = SlotId::Full(coord);
        if !building::can_place(grid, slot, kind) {
            continue;
        }
        let (x, y) = grid::axial_to_pixel(coord, hex_size);
        let diff = (x.hypot(y) - ideal_r).abs();
        if best.is_none_or(|(_, prev)| diff < prev) {
            best = Some((slot, diff));
        }
    }
    best.map(|(s, _)| s)
}

fn count_free_full_hexes(grid: &BaseGrid) -> usize {
    grid.open_hexes()
        .iter()
        .filter(|&&c| building::can_place(grid, SlotId::Full(c), BuildingKind::Turret))
        .count()
}

/// Выбирает наименее ценный модуль для осознанной продажи при полном заполнении сетки
/// (никогда не продаёт Ядро и Узлы).
fn pick_least_valuable_sell_slot(grid: &BaseGrid) -> Option<SlotId> {
    let mut best: Option<(SlotId, f32)> = None;
    for (&slot, b) in grid.buildings() {
        if matches!(b.kind, BuildingKind::Hq | BuildingKind::Node) {
            continue;
        }
        let priority = match b.kind {
            BuildingKind::Generator => 1.0,
            BuildingKind::Engine => 2.0,
            BuildingKind::Barracks => 3.0,
            BuildingKind::Turret => 4.0,
            _ => 10.0,
        } + (b.level as f32) * 2.0;
        if best.is_none_or(|(_, prev)| priority < prev) {
            best = Some((slot, priority));
        }
    }
    best.map(|(s, _)| s)
}
