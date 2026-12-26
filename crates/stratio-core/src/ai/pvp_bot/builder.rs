//! Безлимитная утилити-стройка и апгрейд модулей PvP-бота (`duty cycle`,
//! ранний анлок Стрелков/Титанов, Узлы строго с Lv3, ROI Движков с воротами и осознанная `Sell`).
//! Работает строго поверх `&BotView` и `&EnergyBudget` (без доступа к `&WorldState`).

use crate::building;
use crate::command::GameCommand;
use crate::config::{BalanceConfig, BotArchetypeConfig};
use crate::movement;
use crate::world::PlayerBase;
use stratio_types::{AxialCoord, BuildingKind, SlotId};

use super::budget::{self, EnergyBudget};
use super::memory::{BotMemory, PendingReplace};
use super::perception::BotView;
use super::placement;
use super::power;

/// Кандидат на постройку или апгрейд с оценкой полезности и ценой в Энергии.
struct BuildCandidate {
    score: f32,
    energy_cost: f32,
    cmd: GameCommand,
}

/// Экстренный апгрейд Ядра ради 15-секундного щита, когда Ядро под огнём просело ниже `hq_emergency_shield_hp`.
/// Игнорирует мирные ворота (число зданий и запас Энергии на Lv2–3), чтобы спасти базу.
pub fn pick_emergency_hq_upgrade(
    base: &PlayerBase,
    balance: &BalanceConfig,
) -> Option<GameCommand> {
    let hq_lv = base.grid.hq_level();
    if hq_lv >= 3 || base.combat.has_shield() {
        return None;
    }
    if base.combat.last_attacked_sec >= balance.ai.mobility.escape_combat_window_sec {
        return None;
    }
    let hq_slot = SlotId::Full(AxialCoord { q: 0, r: 0 });
    if !building::can_upgrade(&base.grid, hq_slot) {
        return None;
    }
    let hq_hp_ratio = base
        .grid
        .buildings()
        .get(&hq_slot)
        .filter(|b| b.max_hp > 0.0)
        .map_or(1.0, |b| b.hp / b.max_hp);
    if hq_hp_ratio > balance.ai.base_build.hq_emergency_shield_hp {
        return None;
    }
    let cost = building::upgrade_cost(BuildingKind::Hq, hq_lv + 1, balance);
    if base.economy.energy() >= cost.energy && base.economy.essence() >= cost.essence {
        Some(GameCommand::Upgrade { slot: hq_slot })
    } else {
        None
    }
}

/// Выбирает лучшую постройку, апгрейд или осознанную продажу (`Sell`) за один цикл.
pub fn pick_action(
    view: &BotView<'_>,
    mem: &mut BotMemory,
    budget: &EnergyBudget,
    arch: &BotArchetypeConfig,
    balance: &BalanceConfig,
) -> Option<GameCommand> {
    let base = view.me;
    let cfg = &balance.ai.base_build;
    let ch = &arch.character;
    let hq_lv = base.grid.hq_level();
    let in_combat = budget.in_combat;
    let spendable = budget.spendable;
    let max_spendable = (budget.cap - budget.reserve).max(0.0);
    let energy_ratio = budget.energy_ratio;

    // 0. Если на прошлом цикле мы освободили целый гекс под Узел или Движок — завершаем замену.
    // `Option::take()` извлекает значение и сразу записывает `None`, чтобы намерение не залипло.
    if let Some(pending) = mem.pending_replace.take() {
        let cost = building::build_cost(&base.grid, pending.kind, balance);
        if !in_combat
            && building::can_place(&base.grid, pending.slot, pending.kind)
            && spendable >= cost.energy
            && base.economy.essence() >= cost.essence
        {
            return Some(GameCommand::Build {
                slot: pending.slot,
                kind: pending.kind,
            });
        }
    }

    // 0.5. Апгрейд Ядра (`Lv1 -> Lv2 -> Lv3`) при прохождении ворот числа зданий и наличии ресурсов.
    if let Some(cmd) = pick_hq_upgrade(base, budget, arch, balance) {
        return Some(cmd);
    }
    // При готовой Эссенции и числе зданий придерживаем платные стройки вне боя,
    // чтобы быстро докопить стартовый запас Энергии и выйти в следующее кольцо.
    if !in_combat && is_saving_energy_for_hq_upgrade(base, budget, arch, balance) {
        return None;
    }

    let gen_count = base.grid.count_kind(BuildingKind::Generator);
    let turret_count = base.grid.count_kind(BuildingKind::Turret);
    let barracks_count = base.grid.count_kind(BuildingKind::Barracks);
    let engine_count = base.grid.count_kind(BuildingKind::Engine);
    let combat_count = turret_count + barracks_count;
    let free_full_hexes = placement::count_free_full_hexes(&base.grid);

    let income = building::income_per_sec(&base.grid, balance);
    let expected_drain = budget::estimate_energy_drain(base, budget, balance);
    let margin = cfg.income_margin_range;
    let target_income = expected_drain * (margin[0] + (margin[1] - margin[0]) * ch.greed);

    // Резерв Эссенции под апгрейд Ядра: чем выше `tech_rush`, тем раньше бот придерживает траты Эссенции.
    let saving_for_hq = if hq_lv < 3 {
        let r = cfg.hq_essence_reserve_ratio_range;
        let ratio = r[1] - (r[1] - r[0]) * ch.tech_rush;
        let target_essence = hq_upgrade_essence_target(hq_lv, balance);
        base.economy.essence() >= target_essence * ratio
    } else {
        false
    };

    // Ранний анлок Стрелков на Lv2: если накоплено `>= early_shooter_save_ratio` цены апа Казармы Lv2
    // и база не в бою, придерживаем постройку новых Lv1-зданий до апгрейда.
    let has_lv2_barracks = base
        .grid
        .buildings()
        .values()
        .any(|b| b.kind == BuildingKind::Barracks && b.level >= 2);
    let saving_for_lv2_barracks = if hq_lv == 2
        && !in_combat
        && !has_lv2_barracks
        && gen_count >= 3
        && barracks_count >= 1
    {
        let lv2_cost = building::upgrade_cost(BuildingKind::Barracks, 2, balance).energy;
        spendable >= lv2_cost * cfg.early_shooter_save_ratio && spendable < lv2_cost
    } else {
        false
    };

    let mut best_paid: Option<BuildCandidate> = None;
    let mut best_free: Option<BuildCandidate> = None;
    let mut consider = |score: f32, energy_cost: f32, cmd: GameCommand| {
        if score <= 0.0 {
            return;
        }
        // Бесплатные по Энергии модули (Узлы и Движки в v1.3.0) оцениваем отдельно,
        // чтобы они не простаивали в ожидании Энергии на более приоритетную Турель/Казарму.
        let target = if energy_cost <= 0.0 {
            &mut best_free
        } else {
            &mut best_paid
        };
        if target.as_ref().is_none_or(|prev| score > prev.score) {
            *target = Some(BuildCandidate {
                score,
                energy_cost,
                cmd,
            });
        }
    };

    // 1. Генераторы: на старте Lv1 быстро добираем базовую экономику.
    if !saving_for_lv2_barracks
        && (in_combat || energy_ratio < cfg.gen_stop_energy_ratio)
    {
        let gen_cost = building::build_cost(&base.grid, BuildingKind::Generator, balance);
        if gen_cost.energy <= max_spendable
            && let Some(slot) = placement::pick_packed_generator_slot(&base.grid, balance.world.hex_size)
        {
            let score = if hq_lv == 1 && gen_count < 3 {
                4.0
            } else if income < target_income {
                (1.5 + ch.greed) * ((target_income - income) / target_income.max(1.0) + 0.4)
            } else {
                0.0
            };
            consider(
                score,
                gen_cost.energy,
                GameCommand::Build {
                    slot,
                    kind: BuildingKind::Generator,
                },
            );
        }
    }

    // 2. Боевые модули (Турели / Казармы по целевой доле `effective_turret_share`).
    // Сравниваем кандидатов по `score` до проверки `spendable`, чтобы более дешёвая Турель (`70`)
    // не перехватывала Энергию раньше Казармы (`90`) и не ломала характер архетипа.
    if !saving_for_lv2_barracks {
        let target_turret_share = effective_turret_share(hq_lv, arch, balance);
        let cur_turret_share = if combat_count > 0 {
            turret_count as f32 / combat_count as f32
        } else {
            0.5
        };

        let turret_cost = building::build_cost(&base.grid, BuildingKind::Turret, balance);
        if turret_cost.energy <= max_spendable
            && let Some(slot) = placement::pick_outer_turret_slot(&base.grid, balance.world.hex_size)
        {
            let deficit = (target_turret_share - cur_turret_share).max(0.0);
            let combat_boost = if in_combat { 1.2 } else { 0.0 };
            let base_need = if turret_count == 0 { 2.2 } else { 0.8 };
            let score = base_need + deficit * 2.5 + combat_boost + ch.preservation * 0.6;
            consider(
                score,
                turret_cost.energy,
                GameCommand::Build {
                    slot,
                    kind: BuildingKind::Turret,
                },
            );
        }

        let barracks_cost = building::build_cost(&base.grid, BuildingKind::Barracks, balance);
        if barracks_cost.energy <= max_spendable
            && let Some(slot) = placement::pick_mid_barracks_slot(&base.grid, balance.world.hex_size)
        {
            let deficit = ((1.0 - target_turret_share) - (1.0 - cur_turret_share)).max(0.0);
            let base_need = if barracks_count == 0 { 2.4 } else { 0.8 };
            let score = base_need + deficit * 2.5 + ch.expand_drive * 0.6 + ch.aggression * 0.4;
            consider(
                score,
                barracks_cost.energy,
                GameCommand::Build {
                    slot,
                    kind: BuildingKind::Barracks,
                },
            );
        }
    }

    // 3. Узлы — строго с Ядра Lv3 (`docs/architecture.md` §6); Эссенцию не ждём (она не копится пассивно).
    if hq_lv >= 3 && free_full_hexes <= cfg.node_build_max_free_hexes {
        let node_cost = building::build_cost(&base.grid, BuildingKind::Node, balance);
        if node_cost.energy <= max_spendable
            && base.economy.essence() >= node_cost.essence
            && let Some(slot) =
                placement::pick_outer_node_slot(&base.grid, balance.world.hex_size)
        {
            let scarcity = (cfg.node_build_max_free_hexes + 1 - free_full_hexes) as f32 * 0.7;
            let score = (1.2 + scarcity) * (0.5 + ch.expand_drive);
            consider(
                score,
                node_cost.energy,
                GameCommand::Build {
                    slot,
                    kind: BuildingKind::Node,
                },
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
        let eng_cost = building::build_cost(&base.grid, BuildingKind::Engine, balance);
        if eng_cost.energy <= max_spendable
            && base.economy.essence() >= eng_cost.essence
            && let Some(slot) = placement::pick_inner_engine_slot(view, balance.world.hex_size)
        {
            let speed_gap = (target_speed - cur_speed) / target_speed;
            let hex_penalty = if free_full_hexes <= cfg.engine_low_hex_threshold {
                cfg.engine_low_hex_penalty
            } else {
                1.0
            };
            let score = (1.2 + speed_gap * 2.0) * ch.mobility_drive * hex_penalty;
            consider(
                score,
                eng_cost.energy,
                GameCommand::Build {
                    slot,
                    kind: BuildingKind::Engine,
                },
            );
        }
    }

    // 5. Апгрейды модулей («вширь vs вглубь» + ранний анлок Стрелков Lv2 и Титанов Lv3).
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
        let cost = building::upgrade_cost(b.kind, b.level + 1, balance);
        if cost.energy > max_spendable || base.economy.essence() < cost.essence {
            continue;
        }
        let mut score = 0.9 + ch.upgrade_drive * 1.4;
        if b.kind == BuildingKind::Barracks
            && b.level == 1
            && !has_lv2_barracks
            && gen_count >= 3
        {
            score += 2.6;
        } else if b.kind == BuildingKind::Barracks && b.level == 2 && hq_lv >= 3 && !has_lv3_barracks
        {
            score += 2.8;
        } else if b.kind == BuildingKind::Turret && in_combat {
            score += 1.3;
        } else if b.kind == BuildingKind::Generator && income < target_income {
            score += 1.0 + ch.greed * 0.6;
        }
        consider(score, cost.energy, GameCommand::Upgrade { slot });
    }

    match (best_paid, best_free) {
        (Some(paid), Some(free)) => {
            if spendable >= paid.energy_cost && paid.score >= free.score {
                return Some(paid.cmd);
            }
            // Либо `free` и так приоритетнее, либо `paid` ещё копит Энергию — строим `free` за Эссенцию сразу.
            return Some(free.cmd);
        }
        (Some(paid), None) => {
            if spendable >= paid.energy_cost {
                return Some(paid.cmd);
            }
            // Лучшее действие уже выбрано, но Энергия ещё копится — ждём и не тратим её на дешёвые модули.
            return None;
        }
        (None, Some(free)) => return Some(free.cmd),
        (None, None) => {}
    }

    // 6. Осознанная безопасная продажа (`Sell`) при `free_full_hexes == 0`:
    // освобождаем целый гекс только вне боя и строго под Узел (`Lv3`) или Движок (`Lv2+`),
    // когда ресурсы уже накоплены, и сразу запоминаем `pending_replace` для следующего цикла.
    if free_full_hexes == 0 && !in_combat {
        let node_cost = building::build_cost(&base.grid, BuildingKind::Node, balance);
        let eng_cost = building::build_cost(&base.grid, BuildingKind::Engine, balance);
        let sell_for = if hq_lv >= 3
            && spendable >= node_cost.energy
            && base.economy.essence() >= node_cost.essence
        {
            Some(BuildingKind::Node)
        } else if hq_lv >= 2
            && !saving_for_hq
            && target_speed > 0.0
            && ch.mobility_drive > 0.0
            && cur_speed < target_speed * cfg.engine_build_speed_ratio
            && combat_count >= cfg.engine_min_combat_modules + 1
            && engine_count * cfg.engine_per_combat_modules < combat_count.saturating_sub(1)
            && spendable >= eng_cost.energy
            && base.economy.essence() >= eng_cost.essence
        {
            Some(BuildingKind::Engine)
        } else {
            None
        };

        if let Some(desired_kind) = sell_for
            && let Some(slot) = placement::pick_safe_sell_slot_for_full_hex(
                &base.grid,
                desired_kind,
                arch.role.turret_share,
            )
        {
            mem.pending_replace = Some(PendingReplace {
                slot: SlotId::Full(slot.coord()),
                kind: desired_kind,
            });
            return Some(GameCommand::Sell { slot });
        }
    }

    None
}

/// Проверяет ворота числа зданий, ресурсные пороги и апгрейдит Ядро (`Lv1 -> Lv2 -> Lv3`).
fn pick_hq_upgrade(
    base: &PlayerBase,
    budget: &EnergyBudget,
    arch: &BotArchetypeConfig,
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
    let required = hq_required_buildings(hq_lv, arch, balance);
    if base.grid.buildings().len() < required {
        return None;
    }
    // Выходим в следующее кольцо с запасом Энергии по `risk_tolerance`, чтобы сразу апнуть первые модули.
    if base.economy.energy() < hq_upgrade_min_energy(hq_lv, budget, arch, balance) {
        return None;
    }
    let cost = building::upgrade_cost(BuildingKind::Hq, hq_lv + 1, balance);
    let target_essence = hq_upgrade_essence_target(hq_lv, balance);
    if budget.spendable >= cost.energy && base.economy.essence() >= target_essence {
        Some(GameCommand::Upgrade { slot: hq_slot })
    } else {
        None
    }
}

/// Возвращает `true`, если уже есть здания и Эссенция на следующий уровень Ядра, но не хватает запаса Энергии.
fn is_saving_energy_for_hq_upgrade(
    base: &PlayerBase,
    budget: &EnergyBudget,
    arch: &BotArchetypeConfig,
    balance: &BalanceConfig,
) -> bool {
    let hq_lv = base.grid.hq_level();
    if hq_lv >= 3 {
        return false;
    }
    let hq_slot = SlotId::Full(AxialCoord { q: 0, r: 0 });
    if !building::can_upgrade(&base.grid, hq_slot)
        || base.grid.buildings().len() < hq_required_buildings(hq_lv, arch, balance)
    {
        return false;
    }
    let target_essence = hq_upgrade_essence_target(hq_lv, balance);
    if base.economy.essence() < target_essence {
        return false;
    }
    base.economy.energy() < hq_upgrade_min_energy(hq_lv, budget, arch, balance)
}

/// Минимальный запас Энергии для планового выхода на следующий уровень Ядра (мутируется по `risk_tolerance`).
fn hq_upgrade_min_energy(
    hq_lv: u8,
    budget: &EnergyBudget,
    arch: &BotArchetypeConfig,
    balance: &BalanceConfig,
) -> f32 {
    let r = if hq_lv == 1 {
        balance.ai.base_build.hq_lv2_min_energy_range
    } else {
        balance.ai.base_build.hq_lv3_min_energy_range
    };
    let target = r[1] - (r[1] - r[0]) * arch.character.risk_tolerance;
    target.min(budget.cap * 0.85)
}

/// Минимальное число зданий на базе перед плановым апгрейдом Ядра с уровня `hq_lv`.
fn hq_required_buildings(hq_lv: u8, arch: &BotArchetypeConfig, balance: &BalanceConfig) -> usize {
    let cfg = &balance.ai.base_build;
    let range = if hq_lv == 1 {
        cfg.hq_lv2_buildings_range
    } else {
        cfg.hq_lv3_buildings_range
    };
    let min_b = range[0] as f32;
    let max_b = range[1] as f32;
    (max_b - (max_b - min_b) * arch.character.tech_rush).round() as usize
}

/// Целевой запас Эссенции для апгрейда Ядра (под чистыми тирами `HQ Lv3` само открывает весь Т3).
fn hq_upgrade_essence_target(hq_lv: u8, balance: &BalanceConfig) -> f32 {
    building::upgrade_cost(BuildingKind::Hq, hq_lv + 1, balance).essence
}

/// Целевая доля Турелей на текущем уровне Ядра: на `Lv1` масштабируется отношением реальной
/// силы Турели `Lv1 / Lv2` (`power::turret_power`), на `Lv2+` равна `arch.role.turret_share`.
fn effective_turret_share(hq_lv: u8, arch: &BotArchetypeConfig, balance: &BalanceConfig) -> f32 {
    let tier_factor = (power::turret_power(hq_lv, balance)
        / power::turret_power(2, balance).max(0.01))
    .sqrt()
    .min(1.0);
    arch.role.turret_share * tier_factor
}
