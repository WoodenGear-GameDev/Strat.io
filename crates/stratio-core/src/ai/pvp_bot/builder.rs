//! Безлимитная утилити-стройка и апгрейд модулей PvP-бота (`duty cycle`, лимит Улья на Lv1,
//! ранний анлок Стрелков/Титанов, Узлы строго с Lv3, ROI Движков с воротами и осознанная `Sell`).
//! Работает строго поверх `&BotView` (без доступа к `&WorldState`).

use crate::building::{self, BuildingKind};
use crate::config::{BalanceConfig, BotArchetypeConfig};
use crate::economy;
use crate::movement;
use crate::world::{GameCommand, PlayerBase};

use super::perception::BotView;
use super::{BuildTool, economy_ai, placement};

/// Кандидат на постройку или апгрейд с оценкой полезности.
struct BuildCandidate {
    score: f32,
    cmd: GameCommand,
    tool: BuildTool,
}

/// Выбирает лучшую постройку, апгрейд или осознанную продажу (`Sell`) за один цикл.
pub fn pick_action(
    view: &BotView<'_>,
    arch: &BotArchetypeConfig,
    balance: &BalanceConfig,
) -> Option<(GameCommand, Option<BuildTool>)> {
    let base = view.me;
    let cfg = &balance.ai.base_build;
    let ch = &arch.character;
    let hq_lv = base.grid.hq_level();
    let in_combat = base.combat.last_attacked_sec < balance.pve.hive.combat_pause_sec;
    let reserve = economy_ai::compute_energy_reserve(base, arch, in_combat, balance);
    let spendable = (base.economy.energy - reserve).max(0.0);
    let cap = economy::energy_cap(&base.grid, balance).max(1.0);
    let energy_ratio = base.economy.energy / cap;

    let gen_count = base.grid.count_kind(BuildingKind::Generator);
    let turret_count = base.grid.count_kind(BuildingKind::Turret);
    let barracks_count = base.grid.count_kind(BuildingKind::Barracks);
    let engine_count = base.grid.count_kind(BuildingKind::Engine);
    let combat_count = turret_count + barracks_count;
    let free_full_hexes = placement::count_free_full_hexes(&base.grid);

    let income = economy::income_per_sec(&base.grid, balance);
    let expected_drain = estimate_energy_drain(base, balance);
    let target_income = expected_drain * (1.05 + 0.35 * ch.greed);

    // Резерв Эссенции под апгрейд Ядра для архетипов с высоким `tech_rush`.
    let saving_for_hq = if hq_lv < 3 && ch.tech_rush >= cfg.hq_essence_reserve_tech_rush {
        let next_hq = economy::upgrade_cost(BuildingKind::Hq, hq_lv + 1, balance);
        base.economy.essence >= next_hq.essence * cfg.hq_essence_reserve_ratio
    } else {
        false
    };

    // Ранний анлок Стрелков на Lv1: если накоплено `>= early_shooter_save_ratio` цены апа Казармы Lv2
    // и база не в бою, придерживаем постройку новых Lv1-зданий до апгрейда.
    let has_lv2_barracks = base
        .grid
        .buildings()
        .values()
        .any(|b| b.kind == BuildingKind::Barracks && b.level >= 2);
    let saving_for_lv2_barracks = if hq_lv == 1
        && !in_combat
        && !has_lv2_barracks
        && gen_count >= balance.pve.hive.greedy_lv1_gen_limit
        && barracks_count >= 1
        && combat_count >= 1
    {
        let lv2_cost = economy::upgrade_cost(BuildingKind::Barracks, 2, balance).energy;
        spendable >= lv2_cost * cfg.early_shooter_save_ratio && spendable < lv2_cost
    } else {
        false
    };

    let mut best: Option<BuildCandidate> = None;
    let mut consider = |score: f32, cmd: GameCommand, tool: BuildTool| {
        if score > 0.0 && best.as_ref().is_none_or(|prev| score > prev.score) {
            best = Some(BuildCandidate { score, cmd, tool });
        }
    };

    // 1. Генераторы: на Lv1 в Кольце 1 строго `<= greedy_lv1_gen_limit` (`3`).
    let in_ring1 = base.x.hypot(base.y) <= balance.world.ring1_radius;
    let lv1_gen_capped = hq_lv == 1 && in_ring1 && gen_count >= balance.pve.hive.greedy_lv1_gen_limit;
    if !lv1_gen_capped && !saving_for_lv2_barracks && (in_combat || energy_ratio < cfg.gen_stop_energy_ratio) {
        let gen_cost = economy::build_cost(&base.grid, BuildingKind::Generator, balance);
        if spendable >= gen_cost.energy
            && let Some(slot) = placement::pick_packed_generator_slot(&base.grid, balance.world.hex_size)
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

    // 2. Боевые модули (Турели / Казармы по целевой доле `arch.role.turret_share`).
    if !saving_for_lv2_barracks {
        let cur_turret_share = if combat_count > 0 {
            turret_count as f32 / combat_count as f32
        } else {
            0.5
        };

        let turret_cost = economy::build_cost(&base.grid, BuildingKind::Turret, balance);
        if spendable >= turret_cost.energy
            && let Some(slot) = placement::pick_outer_turret_slot(&base.grid, balance.world.hex_size)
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
            && let Some(slot) = placement::pick_mid_barracks_slot(&base.grid, balance.world.hex_size)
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
    }

    // 3. Узлы — строго с Ядра Lv3 (`docs/architecture.md` §6).
    if hq_lv >= 3 && !saving_for_hq && free_full_hexes <= 4 {
        let node_cost = economy::build_cost(&base.grid, BuildingKind::Node, balance);
        if spendable >= node_cost.energy
            && base.economy.essence >= node_cost.essence
            && let Some(slot) = placement::pick_outer_node_slot(&base.grid, balance.world.hex_size)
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

    // 4. Движки — с Ядра Lv2+, по воротам размера базы и дефициту скорости.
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
            && let Some(slot) = placement::pick_inner_engine_slot(view, balance.world.hex_size)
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

    // 5. Апгрейды модулей («вширь vs вглубь» + ранний анлок Стрелков Lv1 и Титанов Lv3).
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
            && (saving_for_hq
                || target_speed <= 0.0
                || cur_speed >= target_speed * cfg.engine_upgrade_speed_ratio)
        {
            continue;
        }
        let cost = economy::upgrade_cost(b.kind, b.level + 1, balance);
        if spendable < cost.energy || base.economy.essence < cost.essence {
            continue;
        }
        let mut score = 0.9 + ch.upgrade_drive * 1.4;
        if b.kind == BuildingKind::Barracks
            && b.level == 1
            && !has_lv2_barracks
            && gen_count >= balance.pve.hive.greedy_lv1_gen_limit
        {
            score += 2.6;
        } else if b.kind == BuildingKind::Barracks && b.level == 2 && hq_lv >= 3 && !has_lv3_barracks {
            score += 2.8;
        } else if b.kind == BuildingKind::Turret && in_combat {
            score += 1.3;
        } else if b.kind == BuildingKind::Generator && income < target_income {
            score += 1.0 + ch.greed * 0.6;
        }
        consider(score, GameCommand::Upgrade { slot }, BuildTool::Upgrade);
    }

    if let Some(cand) = best {
        return Some((cand.cmd, Some(cand.tool)));
    }

    // 6. Осознанная безопасная продажа (`Sell`), если свободных целых гексов не осталось.
    if free_full_hexes == 0
        && let Some(slot) = placement::pick_safe_sell_slot_for_full_hex(&base.grid)
    {
        return Some((GameCommand::Sell { slot }, None));
    }

    None
}

/// Оценивает ожидаемое потребление энергии по реалистичному `duty cycle`.
fn estimate_energy_drain(base: &PlayerBase, balance: &BalanceConfig) -> f32 {
    let cfg = &balance.ai.base_build;
    let mut drain = 0.0_f32;
    for b in base.grid.buildings().values() {
        if let Some(mode) = b.turret_mode() {
            let stats = balance.combat.turret_level_stats(mode, b.level);
            drain += stats.shot_cost * stats.fire_rate * cfg.turret_duty_cycle;
        } else if let Some((paused, drone_kind)) = b.barracks_info()
            && !paused
        {
            let b_spec = balance.buildings.level(BuildingKind::Barracks, b.level);
            let d_spec = balance.drones.spec(drone_kind);
            let interval = (b_spec.spawn_interval_sec * d_spec.spawn_interval_mult).max(0.2);
            drain += (d_spec.cost / interval) * cfg.barracks_duty_cycle;
        }
    }
    drain
}
