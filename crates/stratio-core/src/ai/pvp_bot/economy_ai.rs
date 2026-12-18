//! Экономическая поддержка базы PvP-бота: боевой резерв энергии (включая резерв на побег ТП),
//! пауза/снятие Казарм с гистерезисом, приоритетный ремонт, ворота апгрейда Ядра и адаптация
//! состава дронов Казарм строго по видимой разведке из `&BotView` (без доступа к `&WorldState`).

use crate::building::{self, BuildingKind, SlotId};
use crate::config::{BalanceConfig, BotArchetypeConfig};
use crate::drone::DroneKind;
use crate::economy;
use crate::grid::AxialCoord;
use crate::movement;
use crate::world::{GameCommand, PlayerBase};

use super::BotMemory;
use super::perception::BotView;

/// Описание одной Казармы при распределении типов дронов.
struct BarracksEntry {
    slot: SlotId,
    level: u8,
    drone: DroneKind,
    paused: bool,
}

/// Кандидат на ремонт с вычисленным приоритетом.
struct RepairCandidate {
    slot: SlotId,
    score: f32,
}

/// Выбирает до одной команды поддержки базы (пауза Казармы, ремонт, апгрейд Ядра или смена дронов).
/// Возвращает `(GameCommand, is_upgrade)`, где `is_upgrade == true` включает паузу инструмента апгрейда.
pub fn pick_action(
    view: &BotView<'_>,
    mem: &mut BotMemory,
    arch: &BotArchetypeConfig,
    balance: &BalanceConfig,
) -> Option<(GameCommand, bool)> {
    let base = view.me;
    let in_combat = base.combat.last_attacked_sec < balance.pve.hive.combat_pause_sec;
    let reserve = compute_energy_reserve(base, arch, in_combat, balance);
    let spendable = (base.economy.energy - reserve).max(0.0);

    // 1. Пауза / снятие с паузы Казарм с обязательным порогом `energy >= reserve + buffer`.
    if let Some(cmd) = pick_barracks_pause(base, reserve, in_combat, balance) {
        return Some((cmd, false));
    }

    // 2. Приоритетный ремонт повреждённых зданий (в бою только Ядро, Узлы и при высоком `preservation` — Турели).
    if let Some(cmd) = pick_repair_action(base, arch, spendable, in_combat, balance) {
        return Some((cmd, false));
    }

    // 3. Апгрейд Ядра (`Lv1 -> Lv2 -> Lv3`) при прохождении ворот числа зданий.
    if let Some(cmd) = pick_hq_upgrade(base, arch, spendable, balance) {
        return Some((cmd, true));
    }

    // 4. Периодическая адаптация состава дронов в Казармах по видимой разведке врага (`6.0` с).
    if mem.barracks_adapt_timer_sec <= 0.0 {
        mem.barracks_adapt_timer_sec = balance.ai.base_build.barracks_adapt_interval_sec;
        if let Some(cmd) = pick_barracks_drone_mode(view, arch, balance) {
            return Some((cmd, false));
        }
    }

    None
}

/// Вычисляет боевой резерв энергии: на Lv1 только под Турели (потолок `25%`),
/// на Lv2–3 — Турели + `escape_tp_reserve_ratio` цены побега (общий потолок `60%`).
pub fn compute_energy_reserve(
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
        if let Some(mode) = b.turret_mode() {
            let stats = balance.combat.turret_level_stats(mode, b.level);
            turret_eps += stats.shot_cost * stats.fire_rate;
        }
    }

    let cap = economy::energy_cap(&base.grid, balance);
    let sec = if in_combat {
        arch.role.turret_reserve_sec
    } else {
        arch.role.turret_reserve_sec * cfg.idle_reserve_mult
    };
    let turret_reserve = turret_eps * sec;

    if base.grid.hq_level() <= 1 {
        return turret_reserve.min(cap * cfg.lv1_reserve_cap_ratio);
    }

    // Оценка цены защитного телепорта по авторитетной формуле ядра (`movement::teleport_cost`).
    let escape_cost = movement::teleport_cost(
        &base.grid,
        base.x,
        base.y,
        base.x + cfg.escape_tp_estimate_dist_px,
        base.y,
        balance,
    );
    let tp_reserve = escape_cost * cfg.escape_tp_reserve_ratio;
    (turret_reserve + tp_reserve).min(cap * cfg.lv23_reserve_cap_ratio)
}

/// Ставит Казармы на паузу при боевом голоде турелей и снимает строго при `energy >= reserve + buffer`.
fn pick_barracks_pause(
    base: &PlayerBase,
    reserve: f32,
    in_combat: bool,
    balance: &BalanceConfig,
) -> Option<GameCommand> {
    let has_turrets = base.grid.count_kind(BuildingKind::Turret) > 0;
    if in_combat && has_turrets && base.economy.energy < reserve {
        let active = base.grid.buildings().iter().find_map(|(&slot, b)| {
            let (paused, drone_kind) = b.barracks_info()?;
            (!paused).then_some((slot, drone_kind))
        });
        if let Some((slot, drone_kind)) = active {
            return Some(GameCommand::SetBarracksMode {
                slot,
                paused: true,
                drone_kind,
            });
        }
    }

    // В бою буфер снятия с паузы удваивается, но порог `reserve + buffer` обязателен всегда.
    let buffer = if in_combat {
        balance.ai.base_build.barracks_resume_buffer * 2.0
    } else {
        balance.ai.base_build.barracks_resume_buffer
    };
    if base.economy.energy >= reserve + buffer {
        let paused = base.grid.buildings().iter().find_map(|(&slot, b)| {
            let (is_paused, drone_kind) = b.barracks_info()?;
            is_paused.then_some((slot, drone_kind))
        });
        if let Some((slot, drone_kind)) = paused {
            return Some(GameCommand::SetBarracksMode {
                slot,
                paused: false,
                drone_kind,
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
    if pres <= balance.ai.base_build.escape_min_preservation || spendable <= 1.0 {
        return None;
    }
    let range = balance.ai.base_build.repair_hp_range;
    let hp_threshold = range[0] + (range[1] - range[0]) * pres;
    let mut best: Option<RepairCandidate> = None;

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
                BuildingKind::Turret
                    if pres >= balance.ai.base_build.repair_turret_combat_min_pres => {}
                _ => continue,
            }
        }
        let repair_cost = (b.max_hp - b.hp) * balance.economy.repair_energy_per_hp;
        if b.kind != BuildingKind::Hq
            && spendable < repair_cost * balance.ai.base_build.repair_partial_min_ratio
        {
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
        if best.as_ref().is_none_or(|prev| score > prev.score) {
            best = Some(RepairCandidate { slot, score });
        }
    }
    best.map(|cand| GameCommand::Repair { slot: cand.slot })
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
    let range = if hq_lv == 1 {
        balance.ai.base_build.hq_lv2_buildings_range
    } else {
        balance.ai.base_build.hq_lv3_buildings_range
    };
    let min_b = range[0] as f32;
    let max_b = range[1] as f32;
    let required = (max_b - (max_b - min_b) * arch.character.tech_rush).round() as usize;
    if base.grid.buildings().len() < required {
        return None;
    }
    let cost = economy::upgrade_cost(BuildingKind::Hq, hq_lv + 1, balance);
    if spendable >= cost.energy && base.economy.essence >= cost.essence {
        Some(GameCommand::Upgrade { slot: hq_slot })
    } else {
        None
    }
}

/// Подстраивает типы дронов в Казармах под `arch.role.army_mix` и видимую разведку врага из `BotView`.
/// Казармы сортируются `Lv1 -> Lv3`, чтобы Lv1 закрывали Рейдеров, а Lv2/Lv3 — Стрелков и Титанов.
fn pick_barracks_drone_mode(
    view: &BotView<'_>,
    arch: &BotArchetypeConfig,
    balance: &BalanceConfig,
) -> Option<GameCommand> {
    let mut barracks: Vec<BarracksEntry> = view
        .me
        .grid
        .buildings()
        .iter()
        .filter_map(|(&slot, b)| {
            let (paused, drone) = b.barracks_info()?;
            Some(BarracksEntry {
                slot,
                level: b.level,
                drone,
                paused,
            })
        })
        .collect();
    if barracks.is_empty() {
        return None;
    }
    barracks.sort_by_key(|entry| entry.level);

    let mut mix = adapted_army_mix(view, arch, &barracks, balance);
    let mix_sum = (mix[0] + mix[1] + mix[2]).max(0.01);
    mix = [mix[0] / mix_sum, mix[1] / mix_sum, mix[2] / mix_sum];

    let total = barracks.len() as f32;
    let mut assigned = [0.0_f32; 3];
    let options = [
        (DroneKind::Raider, 0usize, 1u8),
        (DroneKind::Shooter, 1usize, 2u8),
        (DroneKind::Titan, 2usize, 3u8),
    ];

    for entry in &barracks {
        let mut best_kind = DroneKind::Raider;
        let mut best_deficit = f32::NEG_INFINITY;
        for (kind, idx, min_lv) in options {
            if entry.level < min_lv {
                continue;
            }
            let deficit = mix[idx] - (assigned[idx] / total);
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
        if best_kind != entry.drone {
            return Some(GameCommand::SetBarracksMode {
                slot: entry.slot,
                paused: entry.paused,
                drone_kind: best_kind,
            });
        }
    }
    None
}

/// Сдвигает базовые доли `[Рейдер, Стрелок, Титан]` по видимой разведке врагов (`view.visible_bases`).
fn adapted_army_mix(
    view: &BotView<'_>,
    arch: &BotArchetypeConfig,
    barracks: &[BarracksEntry],
    balance: &BalanceConfig,
) -> [f32; 3] {
    if view.me.grid.hq_level() == 1 && barracks.iter().any(|b| b.level >= 2) {
        return balance.ai.base_build.lv1_shooter_army_mix;
    }

    let mut mix = arch.role.army_mix;
    let mut seen_turrets = 0usize;
    let mut seen_engines = 0usize;
    let mut seen_modules = 0usize;
    for vb in &view.visible_bases {
        seen_turrets += vb.visible_turret_count;
        seen_engines += vb.visible_engine_count;
        seen_modules += vb.visible_module_count;
    }

    if seen_turrets >= 4 {
        mix[0] *= 0.5;
        mix[1] += 0.15;
        mix[2] += 0.15;
    } else if seen_modules >= 3 && seen_turrets <= 1 {
        mix[0] += 0.25;
    }
    if seen_engines >= 1 {
        mix[2] *= 0.5;
        mix[0] += 0.10;
        mix[1] += 0.15;
    }
    mix
}
