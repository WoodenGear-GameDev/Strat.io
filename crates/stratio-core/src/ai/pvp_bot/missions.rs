//! Тактика отряда PvP-бота: 6 миссий с гистерезисом, оценка `win_ratio`, локальное отступление,
//! отзыв из запретного нижнего кольца, автоподкрепление и слияние гарнизона.
//! Работает строго поверх `&BotView` и `mem.seen_bases` (без доступа к `&WorldState`).

use std::collections::BTreeMap;
use std::f32::consts::TAU;

use crate::arena;
use crate::command::GameCommand;
use crate::config::{BalanceConfig, BotArchetypeConfig};
use crate::drone;
use crate::types::{BuildingKind, DroneKind, SlotId};
use crate::world::{PlayerBase, SquadOrder, SquadTarget};

use super::memory::BotMemory;
use super::perception::{self, BotView, Point, SeenBase, VisibleBase, VisibleDrone};

/// Шаг поворота угла патрульной разведки кольца (в радианах, ~54°).
const SCOUT_ANGLE_STEP_RAD: f32 = 0.95;
/// Фиксированные базовые веса статических миссий отряда (для сравнения и гистерезиса переключения).
const DEFEND_HOME_SCORE: f32 = 100.0;
const SCOUT_MISSION_SCORE: f32 = 1.5;
const RALLY_MISSION_SCORE: f32 = 0.5;

/// 6 миссий отряда PvP-бота.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SquadMission {
    DefendHome,
    ContestBeacon { attractor_id: u32 },
    SiegeBase { target_id: u32 },
    RaidHive { target_id: u32 },
    HarvestCrystal { crystal_id: u32 },
    Scout,
    Rally,
}

/// Выбранная миссия с её оценкой полезности.
struct MissionChoice {
    mission: SquadMission,
    score: f32,
}

/// Выбирает до одной тактической команды отряда (`Squad`) за цикл.
/// Возвращает `(GameCommand, triggered_urgent_defend)`.
pub fn pick_action(
    view: &BotView<'_>,
    mem: &mut BotMemory,
    arch: &BotArchetypeConfig,
    urgent_defend: bool,
    balance: &BalanceConfig,
) -> Option<(GameCommand, bool)> {
    let base = view.me;
    let tac = &balance.ai.tactics;
    let ch = &arch.character;
    let squad_drones: Vec<VisibleDrone> = view
        .my_drones
        .iter()
        .copied()
        .filter(|d| d.state.is_squad())
        .collect();
    let garrison_count = view.my_drones.len().saturating_sub(squad_drones.len());

    // 1. Принудительный отзыв из запретного нижнего кольца на Ядре `Lv2–3`.
    let min_border = arena::min_ring_border(base.grid.hq_level(), balance);
    if min_border > 0.0 && !squad_drones.is_empty() {
        let center = squad_centroid(&squad_drones, base);
        let max_depth = max_inner_ring_depth(arch, balance);
        if center.x.hypot(center.y) < min_border - max_depth {
            return recall_to_rally(base, mem, balance);
        }
    }

    // 2. Локальное отступление отряда (`retreat_scan_radius = 320` px) и просадка армии.
    let finishing_hp = current_target_hp_ratio(view, mem);
    if !squad_drones.is_empty()
        && !matches!(mem.mission, SquadMission::DefendHome | SquadMission::Rally)
        && finishing_hp.is_none_or(|hp| hp >= tac.finish_no_retreat_hp)
    {
        let center = squad_centroid(&squad_drones, base);
        let my_power = drones_power(&squad_drones, balance);
        let enemy_local = enemy_power_near(&view.enemy_drones, center, tac.retreat_scan_radius, balance);
        let r_range = tac.retreat_power_ratio_range;
        let retreat_ratio = r_range[0] + (r_range[1] - r_range[0]) * ch.aggression;
        let squad_supply = drones_supply(&squad_drones, balance);
        let siege_depleted = matches!(
            mem.mission,
            SquadMission::SiegeBase { .. } | SquadMission::RaidHive { .. }
        ) && squad_supply < tac.siege_min_squad_drones;
        if enemy_local > my_power * retreat_ratio || siege_depleted {
            return recall_to_rally(base, mem, balance);
        }
    }

    // 3. Выбор миссии с гистерезисом окон удержания (исключение на добивание `< 15%` HP).
    let do_urgent_defend = urgent_defend && finishing_hp.is_none_or(|hp| hp >= tac.finish_no_defend_hp);
    let desired = if do_urgent_defend {
        MissionChoice {
            mission: SquadMission::DefendHome,
            score: DEFEND_HOME_SCORE,
        }
    } else {
        evaluate_best_mission(view, mem, arch, balance)
    };

    let current_valid = is_mission_valid(view, mem.mission, &mem.seen_bases, balance);
    let should_switch = if do_urgent_defend && mem.mission != SquadMission::DefendHome {
        true
    } else if !current_valid {
        true
    } else if desired.mission != mem.mission && mem.mission_hold_sec <= 0.0 {
        desired.score >= mem.mission_score * tac.mission_switch_mult
    } else {
        false
    };

    if should_switch {
        set_mission(mem, desired.mission, desired.score, balance);
    }

    // 4. Синхронизация флага `SquadSetAutoReinforce` (строго по `BotView` + `seen_bases`).
    let want_reinforce = should_auto_reinforce(view, mem, arch, balance);
    if base.squad.auto_reinforce != want_reinforce {
        return Some((
            GameCommand::SquadSetAutoReinforce {
                enabled: want_reinforce,
            },
            false,
        ));
    }

    // 5. Исполнение миссии + слияние гарнизона при выключенном `auto_reinforce`.
    let need_merge = !base.squad.auto_reinforce
        && !squad_drones.is_empty()
        && garrison_count >= tac.garrison_merge_min_drones
        && garrison_count >= squad_drones.len();
    execute_mission(view, mem, arch, balance, need_merge).map(|cmd| (cmd, do_urgent_defend))
}

/// Оценивает `ContestBeacon`, `SiegeBase`, `RaidHive` (строго на Lv1), `Scout` и `Rally`.
fn evaluate_best_mission(
    view: &BotView<'_>,
    mem: &BotMemory,
    arch: &BotArchetypeConfig,
    balance: &BalanceConfig,
) -> MissionChoice {
    let base = view.me;
    let ch = &arch.character;
    let tac = &balance.ai.tactics;
    let hq_lv = base.grid.hq_level();
    // Сравниваем занятый `used_supply` с `supply_cap` в одних единицах supply
    // (а не количество голов — иначе Титаны с `supply_cost = 3` не могли набрать `min_wave`).
    let supply_cap = drone::total_supply_cap(&base.grid, balance).max(1) as usize;
    let used_supply = drones_supply(&view.my_drones, balance);
    let wave_r = tac.wave_ready_ratio_range;
    let min_wave_supply = if hq_lv == 1 {
        2usize
    } else {
        let ratio = wave_r[1] - (wave_r[1] - wave_r[0]) * ch.aggression;
        ((supply_cap as f32) * ratio).round().max(3.0) as usize
    };
    let in_field = view.my_drones.iter().any(|d| d.state.is_squad());
    let wave_ready = used_supply >= min_wave_supply || (in_field && used_supply >= 2);
    let my_power = drones_power(&view.my_drones, balance);
    let has_ranged = view.my_drones.iter().any(|d| d.kind != DroneKind::Raider);

    let mut best = MissionChoice {
        mission: SquadMission::Rally,
        score: RALLY_MISSION_SCORE,
    };
    if !mem.combat_ready && !in_field {
        return best;
    }

    // A. `ContestBeacon` (активный Аттрактор или `<= 15` с телеграфа).
    let min_border = arena::min_ring_border(hq_lv, balance);
    let max_depth = max_inner_ring_depth(arch, balance);
    let shooter_supply = balance.drones.shooter.supply_cost as usize;
    // При `!has_ranged` все живые дроны — Рейдеры (`supply_cost = 1`), поэтому `len()` равен занятому supply.
    // Если свободного места под Стрелка уже нет, разрешаем Lv1-боту бить целый Аттрактор Рейдерами.
    let raiders_blocked_cap = !has_ranged && view.my_drones.len() + shooter_supply > supply_cap;
    if wave_ready {
        for attr in &view.attractors {
            if attr.telegraph_remaining_sec > tac.beacon_telegraph_lead_sec {
                continue;
            }
            if hq_lv == 1
                && !has_ranged
                && !raiders_blocked_cap
                && attr.hp_ratio >= tac.beacon_lv1_min_damaged_hp
            {
                continue;
            }
            // Не выбираем Аттрактор глубже порога отзыва в нижнем кольце, чтобы не гонять отряд туда-сюда.
            let attr_r = attr.pos.x.hypot(attr.pos.y);
            if min_border > 0.0 && attr_r < min_border - max_depth {
                continue;
            }
            let dist = (attr.pos.x - base.x).hypot(attr.pos.y - base.y);
            let ring_ok = hq_lv > attr.ring || attr.ring + 1 == hq_lv;
            if !ring_ok && dist > tac.beacon_cross_ring_max_dist {
                continue;
            }
            let score = (4.5 + ch.opportunism * 2.5) / (1.0 + dist / 1200.0);
            if score > best.score {
                best = MissionChoice {
                    mission: SquadMission::ContestBeacon {
                        attractor_id: attr.id,
                    },
                    score,
                };
            }
        }
    }

    // B. `SiegeBase` и `RaidHive` (рейд Улья **строго на Ядре Lv1**).
    if wave_ready && my_power > 0.0 {
        let w_range = tac.siege_win_ratio_range;
        let win_threshold = w_range[1] - (w_range[1] - w_range[0]) * ch.aggression;

        for (&target_id, seen) in &mem.seen_bases {
            if seen.has_shield {
                continue;
            }
            if seen.is_hive && hq_lv != 1 {
                continue;
            }
            let dist = (seen.pos.x - base.x).hypot(seen.pos.y - base.y);
            let defense = if seen.is_hive {
                seen.defense_power.max(tac.hive_min_defense_power)
            } else {
                seen.defense_power.max(3.0)
            };
            let threshold = if seen.is_hive && seen.hp_ratio < tac.hive_damaged_hp {
                win_threshold * tac.hive_damaged_threshold_mult
            } else {
                win_threshold
            };
            let win_ratio = my_power / defense;
            if win_ratio < threshold {
                continue;
            }
            let finish_bonus = (1.0 - seen.hp_ratio) * 2.5 * (0.5 + ch.opportunism);
            let bare_bonus = if seen.turret_count == 0 {
                1.4 * (0.5 + ch.opportunism)
            } else {
                0.0
            };
            let score = (2.2 * win_ratio + finish_bonus + bare_bonus) / (1.0 + dist / 1400.0);
            let mission = if seen.is_hive {
                SquadMission::RaidHive { target_id }
            } else {
                SquadMission::SiegeBase { target_id }
            };
            if score > best.score {
                best = MissionChoice { mission, score };
            }
        }
    }

    // C. `HarvestCrystal` — сбор ближайшего видимого золотого кристалла (особенно выгодного крупного).
    if !view.my_drones.is_empty() && !view.crystals.is_empty() {
        let min_border = arena::min_ring_border(hq_lv, balance);
        let origin = squad_centroid(&view.my_drones, base);
        for c in &view.crystals {
            if min_border > 0.0 && c.pos.x.hypot(c.pos.y) < min_border {
                continue;
            }
            let dist = (c.pos.x - origin.x).hypot(c.pos.y - origin.y);
            let value = if c.is_large { 2.5 } else { 1.9 };
            let score = value / (1.0 + dist / 600.0);
            if score > best.score {
                best = MissionChoice {
                    mission: SquadMission::HarvestCrystal { crystal_id: c.id },
                    score,
                };
            }
        }
    }

    // D. `Scout` — если армия есть, но более выгодной цели не видно.
    let can_scout = wave_ready || (arch.role.turret_share >= 0.70 && !view.my_drones.is_empty());
    if can_scout && best.score < 1.6 {
        best = MissionChoice {
            mission: SquadMission::Scout,
            score: SCOUT_MISSION_SCORE,
        };
    }

    best
}

/// Преобразует активную миссию в команду `GameCommand` (модули выбираются **только** из `VisibleBase`).
fn execute_mission(
    view: &BotView<'_>,
    mem: &mut BotMemory,
    arch: &BotArchetypeConfig,
    balance: &BalanceConfig,
    force_resend: bool,
) -> Option<GameCommand> {
    let base = view.me;
    let tac = &balance.ai.tactics;
    match mem.mission {
        SquadMission::DefendHome | SquadMission::Rally => {
            if !matches!(base.squad.order, SquadOrder::None) {
                return Some(GameCommand::SquadRecallHome);
            }
            None
        }
        SquadMission::ContestBeacon { attractor_id } => {
            let _attr = view.attractors.iter().find(|a| a.id == attractor_id)?;
            if !force_resend
                && base.squad.order.is_targeting_attractor(attractor_id)
                && mem.last_order_age_sec < tac.order_antispam_sec
            {
                return None;
            }
            mem.last_order_age_sec = 0.0;
            Some(GameCommand::SquadOrderAttractor { attractor_id })
        }
        SquadMission::SiegeBase { target_id } | SquadMission::RaidHive { target_id } => {
            let is_hive = matches!(mem.mission, SquadMission::RaidHive { .. });
            // Выбираем модуль **строго** из видимых прямо сейчас `visible_modules`!
            if let Some(vb) = view.visible_bases.iter().find(|b| b.id == target_id)
                && let Some(slot) = pick_visible_target_module(vb, view, arch, is_hive, balance)
            {
                let already = base.squad.order.is_targeting_entity(target_id, Some(slot));
                if already && !force_resend && mem.last_order_age_sec < tac.order_antispam_sec {
                    return None;
                }
                mem.last_order_age_sec = 0.0;
                return Some(GameCommand::SquadOrderEntity {
                    target_player_id: target_id,
                    slot,
                });
            }
            // Цель в тумане: летим в последнюю известную точку из `seen_bases` без подглядывания модулей.
            let seen = mem.seen_bases.get(&target_id)?;
            issue_point_order(base, mem, seen.pos, tac, force_resend)
        }
        SquadMission::HarvestCrystal { crystal_id } => {
            let _crystal = view.crystals.iter().find(|c| c.id == crystal_id)?;
            if !force_resend
                && base.squad.order.is_targeting_crystal(crystal_id)
                && mem.last_order_age_sec < tac.order_antispam_sec
            {
                return None;
            }
            mem.last_order_age_sec = 0.0;
            Some(GameCommand::SquadOrderCrystal { crystal_id })
        }
        SquadMission::Scout => {
            let pt = pick_scout_point(view, mem, arch, balance);
            issue_point_order(base, mem, pt, tac, force_resend)
        }
    }
}

fn recall_to_rally(
    base: &PlayerBase,
    mem: &mut BotMemory,
    balance: &BalanceConfig,
) -> Option<(GameCommand, bool)> {
    set_mission(mem, SquadMission::Rally, RALLY_MISSION_SCORE, balance);
    if base.squad.auto_reinforce {
        Some((GameCommand::SquadSetAutoReinforce { enabled: false }, false))
    } else if !matches!(base.squad.order, SquadOrder::None) {
        Some((GameCommand::SquadRecallHome, false))
    } else {
        None
    }
}

/// Единая точка смены миссии отряда: синхронно обновляет миссию, её вес, таймер удержания и антиспам.
fn set_mission(
    mem: &mut BotMemory,
    mission: SquadMission,
    score: f32,
    balance: &BalanceConfig,
) {
    mem.mission = mission;
    mem.mission_score = score;
    mem.mission_hold_sec = mission_hold_duration(mission, balance);
    mem.last_order_age_sec = balance.ai.tactics.order_antispam_sec;
}

fn issue_point_order(
    base: &PlayerBase,
    mem: &mut BotMemory,
    pos: Point,
    tac: &crate::config::BotTacticsConfig,
    force_resend: bool,
) -> Option<GameCommand> {
    if !force_resend
        && let SquadOrder::Active {
            target: SquadTarget::Point { x: cx, y: cy },
            ..
        } = base.squad.order
        && (cx - pos.x).hypot(cy - pos.y) < tac.order_antispam_dist
        && mem.last_order_age_sec < tac.order_antispam_sec
    {
        return None;
    }
    mem.last_order_age_sec = 0.0;
    Some(GameCommand::SquadOrderPoint { x: pos.x, y: pos.y })
}

/// Приоритеты модулей внутри видимой базы `vb` (только по `vb.visible_modules`).
fn pick_visible_target_module(
    vb: &VisibleBase,
    view: &BotView<'_>,
    arch: &BotArchetypeConfig,
    is_hive: bool,
    balance: &BalanceConfig,
) -> Option<SlotId> {
    let finish_hp = balance.ai.tactics.hq_finish_focus_hp;
    if let Some(hq) = vb
        .visible_modules
        .iter()
        .find(|m| m.kind == BuildingKind::Hq && m.hp_ratio < finish_hp)
    {
        return Some(hq.slot);
    }

    let raiders = view
        .my_drones
        .iter()
        .filter(|d| d.kind == DroneKind::Raider)
        .count();
    let raiders_majority = !view.my_drones.is_empty() && raiders * 2 > view.my_drones.len();

    vb.visible_modules
        .iter()
        .min_by_key(|m| {
            if is_hive {
                if raiders_majority {
                    // Рейдеры бьют Генераторы с бонусом 1.70x (против 0.45x по Турелям/Ядру) и добывают Эссенцию.
                    match m.kind {
                        BuildingKind::Generator => 0,
                        BuildingKind::Barracks => 1,
                        BuildingKind::Turret => 2,
                        BuildingKind::Hq => 3,
                        _ => 4,
                    }
                } else {
                    match m.kind {
                        BuildingKind::Turret => 0,
                        BuildingKind::Hq => 1,
                        BuildingKind::Generator => 2,
                        BuildingKind::Barracks => 3,
                        _ => 4,
                    }
                }
            } else if arch.role.prefer_node_snipe {
                if raiders_majority {
                    match m.kind {
                        BuildingKind::Generator => 0,
                        BuildingKind::Node => 1,
                        BuildingKind::Barracks => 2,
                        BuildingKind::Engine => 3,
                        _ => 4,
                    }
                } else {
                    match m.kind {
                        BuildingKind::Node => 0,
                        BuildingKind::Generator => 1,
                        BuildingKind::Barracks => 2,
                        BuildingKind::Engine => 3,
                        _ => 4,
                    }
                }
            } else if raiders_majority {
                match m.kind {
                    BuildingKind::Generator => 0,
                    BuildingKind::Barracks => 1,
                    BuildingKind::Engine => 2,
                    BuildingKind::Turret => 3,
                    BuildingKind::Node => 4,
                    BuildingKind::Hq => 5,
                }
            } else {
                match m.kind {
                    BuildingKind::Barracks => 0,
                    BuildingKind::Engine => 1,
                    BuildingKind::Turret => 2,
                    BuildingKind::Node => 3,
                    BuildingKind::Hq => 4,
                    BuildingKind::Generator => 5,
                }
            }
        })
        .map(|m| m.slot)
}

/// Разведка строго по легальным глобальным маркерам (`intruder_pings`, `red_fog`, `top_leaders`)
/// и обходу равновесного радиуса своего кольца.
fn pick_scout_point(
    view: &BotView<'_>,
    mem: &mut BotMemory,
    arch: &BotArchetypeConfig,
    balance: &BalanceConfig,
) -> Point {
    let hq_lv = view.me.grid.hq_level();
    let min_r = arena::min_ring_border(hq_lv, balance);
    let max_r = match hq_lv {
        1 => balance.world.ring1_radius,
        2 => balance.world.ring2_radius,
        _ => balance.world.map_radius - 160.0,
    };
    let in_my_ring = |pt: &Point| {
        let r = pt.x.hypot(pt.y);
        r >= min_r && r <= max_r
    };

    if arch.character.aggression >= 0.60
        && let Some(&ping) = view.intruder_pings.iter().find(|p| in_my_ring(p))
    {
        return ping;
    }
    if arch.character.opportunism >= 0.55
        && let Some(&spot) = view.red_fog.iter().find(|p| in_my_ring(p))
    {
        return spot;
    }
    if let Some(&leader) = view.top_leaders.iter().find(|p| in_my_ring(p)) {
        return leader;
    }

    mem.scout_angle = (mem.scout_angle + SCOUT_ANGLE_STEP_RAD).rem_euclid(TAU);
    let radius = if arch.role.prefer_border_camp && min_r > 0.0 {
        min_r + 120.0
    } else {
        arena::equilibrium_radius(hq_lv, balance)
    };
    Point {
        x: radius * mem.scout_angle.cos(),
        y: radius * mem.scout_angle.sin(),
    }
}

fn should_auto_reinforce(
    view: &BotView<'_>,
    mem: &BotMemory,
    arch: &BotArchetypeConfig,
    balance: &BalanceConfig,
) -> bool {
    if !arch.role.uses_reinforce {
        return false;
    }
    let target_pos = match mem.mission {
        SquadMission::SiegeBase { target_id } | SquadMission::RaidHive { target_id } => view
            .visible_bases
            .iter()
            .find(|b| b.id == target_id)
            .map(|b| b.pos)
            .or_else(|| mem.seen_bases.get(&target_id).map(|s| s.pos)),
        SquadMission::ContestBeacon { attractor_id } => view
            .attractors
            .iter()
            .find(|a| a.id == attractor_id && a.is_active)
            .map(|a| a.pos),
        _ => None,
    };
    let Some(pos) = target_pos else {
        return false;
    };
    let min_border = arena::min_ring_border(view.me.grid.hq_level(), balance);
    if min_border <= 0.0 {
        return true;
    }
    !segment_enters_inner_circle(view.me.x, view.me.y, pos.x, pos.y, min_border)
}

fn segment_enters_inner_circle(ax: f32, ay: f32, bx: f32, by: f32, radius: f32) -> bool {
    let dx = bx - ax;
    let dy = by - ay;
    let len_sq = dx * dx + dy * dy;
    let t = if len_sq > 1e-4 {
        (-(ax * dx + ay * dy) / len_sq).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (ax + dx * t).hypot(ay + dy * t) < radius
}

fn is_mission_valid(
    view: &BotView<'_>,
    mission: SquadMission,
    seen_bases: &BTreeMap<u32, SeenBase>,
    balance: &BalanceConfig,
) -> bool {
    match mission {
        SquadMission::DefendHome => {
            view.me.combat.last_attacked_sec < balance.ai.tactics.defend_home_window_sec
        }
        SquadMission::ContestBeacon { attractor_id } => {
            view.attractors.iter().any(|a| a.id == attractor_id)
        }
        SquadMission::SiegeBase { target_id } => {
            seen_bases.get(&target_id).is_some_and(|s| !s.has_shield)
        }
        SquadMission::RaidHive { target_id } => {
            view.me.grid.hq_level() == 1 && seen_bases.contains_key(&target_id)
        }
        SquadMission::HarvestCrystal { crystal_id } => {
            view.crystals.iter().any(|c| c.id == crystal_id)
        }
        SquadMission::Scout | SquadMission::Rally => true,
    }
}

fn mission_hold_duration(mission: SquadMission, balance: &BalanceConfig) -> f32 {
    let tac = &balance.ai.tactics;
    match mission {
        SquadMission::DefendHome => tac.mission_hold_defend_sec,
        SquadMission::ContestBeacon { .. } => tac.mission_hold_beacon_sec,
        SquadMission::SiegeBase { .. } | SquadMission::RaidHive { .. } => tac.mission_hold_siege_sec,
        SquadMission::HarvestCrystal { .. } => tac.mission_hold_scout_sec.min(2.0),
        SquadMission::Scout => tac.mission_hold_scout_sec,
        SquadMission::Rally => tac.mission_hold_rally_sec,
    }
}

fn current_target_hp_ratio(view: &BotView<'_>, mem: &BotMemory) -> Option<f32> {
    match mem.mission {
        SquadMission::ContestBeacon { attractor_id } => view
            .attractors
            .iter()
            .find(|a| a.id == attractor_id)
            .map(|a| a.hp_ratio),
        SquadMission::SiegeBase { target_id } | SquadMission::RaidHive { target_id } => {
            mem.seen_bases.get(&target_id).map(|s| s.hp_ratio)
        }
        _ => None,
    }
}

pub(super) fn enemy_power_near(
    enemies: &[VisibleDrone],
    center: Point,
    radius: f32,
    balance: &BalanceConfig,
) -> f32 {
    enemies
        .iter()
        .filter(|d| (d.pos.x - center.x).hypot(d.pos.y - center.y) <= radius)
        .map(|d| perception::drone_power(d.kind, balance))
        .sum()
}

fn drones_power(drones: &[VisibleDrone], balance: &BalanceConfig) -> f32 {
    drones
        .iter()
        .map(|d| perception::drone_power(d.kind, balance))
        .sum()
}

fn drones_supply(drones: &[VisibleDrone], balance: &BalanceConfig) -> usize {
    drones
        .iter()
        .map(|d| balance.drones.spec(d.kind).supply_cost as usize)
        .sum()
}

fn squad_centroid(drones: &[VisibleDrone], fallback: &PlayerBase) -> Point {
    if drones.is_empty() {
        return Point {
            x: fallback.x,
            y: fallback.y,
        };
    }
    let n = drones.len() as f32;
    let sx: f32 = drones.iter().map(|d| d.pos.x).sum();
    let sy: f32 = drones.iter().map(|d| d.pos.y).sum();
    Point {
        x: sx / n,
        y: sy / n,
    }
}

/// Максимальная глубина залёта отряда в запретное нижнее кольцо для текущего архетипа.
fn max_inner_ring_depth(arch: &BotArchetypeConfig, balance: &BalanceConfig) -> f32 {
    let range = balance.ai.tactics.inner_ring_max_depth_range;
    range[0] + (range[1] - range[0]) * arch.character.risk_tolerance
}
