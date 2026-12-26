//! Тактика отряда PvP-бота: 6 миссий с гистерезисом, оценка `win_ratio`, локальное отступление,
//! отзыв из запретного нижнего кольца, автоподкрепление и слияние гарнизона.
//! Работает строго поверх `&BotView` и `mem.seen_bases` (без доступа к `&WorldState`).

use std::collections::BTreeMap;
use std::f32::consts::TAU;

use crate::arena;
use crate::building;
use crate::command::GameCommand;
use crate::config::{BalanceConfig, BotArchetypeConfig};
use crate::drone;
use stratio_types::{OrderTarget, StaticTargetRef, TargetSlot};
use crate::world::{PlayerBase, SquadOrder};

use super::memory::BotMemory;
use super::perception::{BotView, Point, SeenBase, VisibleDrone};
use super::power;
use super::target_select;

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
    let tac = &balance.ai.missions;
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
        let my_power = power::drones_power(&squad_drones, balance);
        let enemy_local =
            power::drones_power_near(&view.enemy_drones, center, tac.retreat_scan_radius, balance);
        let r_range = tac.retreat_power_ratio_range;
        let retreat_ratio = r_range[0] + (r_range[1] - r_range[0]) * ch.aggression;
        let squad_supply = drones_supply(&squad_drones, balance);
        let siege_depleted = matches!(
            mem.mission,
            SquadMission::SiegeBase { .. }
        ) && squad_supply < tac.siege_min_squad_drones;
        let outnumbered = enemy_local > my_power * retreat_ratio;
        if outnumbered || siege_depleted {
            // Запоминаем реальную силу обороны цели в `seen_bases`, чтобы через `2.0` с в `Rally`
            // отряд не развернулся обратно на ту же базу, пока дома не докопится подкрепление.
            if outnumbered
                && let SquadMission::SiegeBase { target_id } = mem.mission
                && let Some(seen) = mem.seen_bases.get_mut(&target_id)
            {
                seen.defense_power = seen.defense_power.max(enemy_local);
                seen.age_sec = 0.0;
            }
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

/// Оценивает `ContestBeacon`, `SiegeBase`, `HarvestCrystal`, `Scout` и `Rally`.
fn evaluate_best_mission(
    view: &BotView<'_>,
    mem: &BotMemory,
    arch: &BotArchetypeConfig,
    balance: &BalanceConfig,
) -> MissionChoice {
    let base = view.me;
    let ch = &arch.character;
    let tac = &balance.ai.missions;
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
    let my_power = power::drones_power(&view.my_drones, balance);

    let mut best = MissionChoice {
        mission: SquadMission::Rally,
        score: RALLY_MISSION_SCORE,
    };
    let (hp_sum, max_hp_sum) = base
        .grid
        .buildings()
        .values()
        .fold((0.0_f32, 0.0_f32), |(hp, max_hp), b| {
            (hp + b.hp, max_hp + b.max_hp)
        });
    let hp_ratio = if max_hp_sum > 0.0 {
        hp_sum / max_hp_sum
    } else {
        1.0
    };
    let cap = building::energy_cap(&base.grid, balance).max(1.0);
    let energy_ratio = base.economy.energy() / cap;

    let can_fight = mem.combat_ready || in_field;
    let base_healthy = hp_ratio >= balance.ai.pacing.combat_ready_enter_hp;
    // Если база побита и отряд дома — держим `Rally` на оборону; при целой базе и пустом баке
    // боевые вылеты закрыты, но безопасный сбор ближайших кристаллов остаётся открыт.
    if !can_fight && !base_healthy {
        return best;
    }

    // A. `ContestBeacon` (активный Аттрактор или `<= 15` с телеграфа; только с `HQ Lv2+`,
    // так как в Кольце 1 Аттракторов нет, а Рейдерам Lv1 невыгодно лететь в Кольцо 2).
    let min_border = arena::min_ring_border(hq_lv, balance);
    let max_depth = max_inner_ring_depth(arch, balance);
    if can_fight && wave_ready && hq_lv >= 2 {
        for attr in &view.attractors {
            if attr.telegraph_remaining_sec > tac.beacon_telegraph_lead_sec {
                continue;
            }
            // Не выбираем Аттрактор глубже порога отзыва в нижнем кольце, чтобы не гонять отряд туда-сюда.
            let attr_r = attr.pos.x.hypot(attr.pos.y);
            if min_border > 0.0 && attr_r < min_border - max_depth {
                continue;
            }
            let dist = (attr.pos.x - base.x).hypot(attr.pos.y - base.y);
            let ring_ok = hq_lv > attr.ring;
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

    // B. `SiegeBase` (осада видимой базы противника без щита).
    if can_fight && wave_ready && my_power > 0.0 {
        let w_range = tac.siege_win_ratio_range;
        let win_threshold = w_range[1] - (w_range[1] - w_range[0]) * ch.aggression;

        for (&target_id, seen) in &mem.seen_bases {
            if seen.has_shield {
                continue;
            }
            let dist = (seen.pos.x - base.x).hypot(seen.pos.y - base.y);
            let defense = seen.defense_power.max(3.0);
            let win_ratio = my_power / defense;
            if win_ratio < win_threshold {
                continue;
            }
            let finish_bonus = (1.0 - seen.hp_ratio) * 2.5 * (0.5 + ch.opportunism);
            let bare_bonus = if seen.turret_count == 0 {
                1.4 * (0.5 + ch.opportunism)
            } else {
                0.0
            };
            let score = (2.2 * win_ratio + finish_bonus + bare_bonus) / (1.0 + dist / 1400.0);
            if score > best.score {
                best = MissionChoice {
                    mission: SquadMission::SiegeBase { target_id },
                    score,
                };
            }
        }
    }

    // C. `HarvestCrystal` — сбор ближайшего видимого золотого кристалла (особенно выгодного крупного).
    // Ценность растёт при голоде по энергии и высокой жадности `greed`, а бонус крупного считается из `pve.toml`.
    if !view.my_drones.is_empty() && !view.crystals.is_empty() {
        let energy_need = (1.0 - energy_ratio).clamp(0.0, 1.0);
        let hunger = (energy_need + ch.greed) * 0.5;
        let r = tac.crystal_score_range;
        let base_value = r[0] + (r[1] - r[0]) * hunger;
        let crystal_cfg = &balance.pve.crystal;
        let large_mult = (crystal_cfg.large_energy / crystal_cfg.small_energy.max(1.0)).sqrt();

        let origin = squad_centroid(&view.my_drones, base);
        for c in &view.crystals {
            if min_border > 0.0 && c.pos.x.hypot(c.pos.y) < min_border {
                continue;
            }
            let dist = (c.pos.x - origin.x).hypot(c.pos.y - origin.y);
            let value = if c.is_large {
                base_value * large_mult
            } else {
                base_value
            };
            let score = value / (1.0 + dist / 1000.0);
            if score > best.score {
                best = MissionChoice {
                    mission: SquadMission::HarvestCrystal { crystal_id: c.id },
                    score,
                };
            }
        }
    }

    // D. `Scout` — если армия есть, но более выгодной цели не видно.
    // Чем выше `turret_share` (базу держат турели, а дроны нужны как «глаза»), тем меньшего отряда хватает для разведки.
    let scout_min_supply = ((min_wave_supply as f32) * (1.0 - arch.role.turret_share))
        .round()
        .max(1.0) as usize;
    let can_scout = can_fight && (wave_ready || used_supply >= scout_min_supply);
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
    let tac = &balance.ai.missions;
    match mem.mission {
        SquadMission::Rally => {
            if !matches!(base.squad.order, SquadOrder::None) {
                return Some(GameCommand::SquadRecallHome);
            }
            None
        }
        SquadMission::DefendHome => {
            // Гарнизон в Stratio бьёт только вражеских дронов и игнорирует здания.
            // Если рядом нет вражеских дронов, но вплотную стоит вражеская база-пушечник —
            // поднимаем гарнизон в контратаку по её модулям вместо бесполезного кружения дома.
            let my_pos = Point {
                x: base.x,
                y: base.y,
            };
            let my_zr = arena::zone_radius(base.grid.hq_level(), balance);
            let def_r = my_zr + tac.defense_scan_extra_px;
            let enemy_drones_near =
                power::drones_power_near(&view.enemy_drones, my_pos, def_r, balance) > 0.0;

            if !enemy_drones_near && !view.my_drones.is_empty() {
                let close_attacker = view
                    .visible_bases
                    .iter()
                    .filter(|vb| {
                        !vb.has_shield
                            && (vb.pos.x - base.x).hypot(vb.pos.y - base.y)
                                <= my_zr + vb.zone_radius + tac.defense_scan_extra_px + 130.0
                    })
                    .min_by(|a, b| {
                        let da = (a.pos.x - base.x).hypot(a.pos.y - base.y);
                        let db = (b.pos.x - base.x).hypot(b.pos.y - base.y);
                        da.total_cmp(&db)
                    });

                if let Some(vb) = close_attacker
                    && let Some(slot) =
                        target_select::pick_drone_target(vb, my_pos, view, mem, arch, balance)
                {
                    let already = base.squad.order.is_targeting_entity(vb.id, Some(slot));
                    if already && !force_resend && mem.last_order_age_sec < tac.order_antispam_sec {
                        return None;
                    }
                    mem.last_order_age_sec = 0.0;
                    return Some(GameCommand::SquadOrder(OrderTarget::Focus(
                        StaticTargetRef::Building(TargetSlot {
                            owner_id: vb.id,
                            slot,
                        }),
                    )));
                }
            }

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
            Some(GameCommand::SquadOrder(OrderTarget::Focus(
                StaticTargetRef::Attractor(attractor_id),
            )))
        }
        SquadMission::SiegeBase { target_id } => {
            // Выбираем модуль **строго** из видимых прямо сейчас `visible_modules` через `target_select`!
            if let Some(vb) = view.visible_bases.iter().find(|b| b.id == target_id) {
                let origin = squad_centroid(&view.my_drones, base);
                if let Some(slot) =
                    target_select::pick_drone_target(vb, origin, view, mem, arch, balance)
                {
                    let already = base.squad.order.is_targeting_entity(target_id, Some(slot));
                    if already && !force_resend && mem.last_order_age_sec < tac.order_antispam_sec {
                        return None;
                    }
                    mem.last_order_age_sec = 0.0;
                    return Some(GameCommand::SquadOrder(OrderTarget::Focus(
                        StaticTargetRef::Building(TargetSlot {
                            owner_id: target_id,
                            slot,
                        }),
                    )));
                }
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
            Some(GameCommand::SquadOrder(OrderTarget::Focus(
                StaticTargetRef::Crystal(crystal_id),
            )))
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
    mem.last_order_age_sec = balance.ai.missions.order_antispam_sec;
}

fn issue_point_order(
    base: &PlayerBase,
    mem: &mut BotMemory,
    pos: Point,
    tac: &crate::config::BotMissionsConfig,
    force_resend: bool,
) -> Option<GameCommand> {
    if !force_resend
        && let SquadOrder::Active {
            target: OrderTarget::Point { x: cx, y: cy },
            ..
        } = base.squad.order
        && (cx - pos.x).hypot(cy - pos.y) < tac.order_antispam_dist
        && mem.last_order_age_sec < tac.order_antispam_sec
    {
        return None;
    }
    mem.last_order_age_sec = 0.0;
    Some(GameCommand::SquadOrder(OrderTarget::Point {
        x: pos.x,
        y: pos.y,
    }))
}

/// Разведка строго по легальным глобальным маркерам (`red_fog`)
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

    let base = view.me;
    let max_dist = balance.ai.missions.red_fog_scout_max_dist * arch.character.opportunism;
    let nearest_fog = view
        .red_fog
        .iter()
        .copied()
        .filter(|p| in_my_ring(p) && (p.x - base.x).hypot(p.y - base.y) <= max_dist)
        .min_by(|a, b| {
            let da = (a.x - base.x).hypot(a.y - base.y);
            let db = (b.x - base.x).hypot(b.y - base.y);
            da.total_cmp(&db)
        });
    if let Some(spot) = nearest_fog {
        return spot;
    }

    mem.scout_angle = (mem.scout_angle + SCOUT_ANGLE_STEP_RAD).rem_euclid(TAU);
    let radius = if arch.role.prefer_border_camp && min_r > 0.0 {
        min_r + 260.0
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
        SquadMission::SiegeBase { target_id } => view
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
            view.me.combat.last_attacked_sec < balance.ai.missions.defend_home_window_sec
        }
        SquadMission::ContestBeacon { attractor_id } => {
            view.attractors.iter().any(|a| a.id == attractor_id)
        }
        SquadMission::SiegeBase { target_id } => {
            seen_bases.get(&target_id).is_some_and(|s| !s.has_shield)
        }
        SquadMission::HarvestCrystal { crystal_id } => {
            view.crystals.iter().any(|c| c.id == crystal_id)
        }
        SquadMission::Scout | SquadMission::Rally => true,
    }
}

fn mission_hold_duration(mission: SquadMission, balance: &BalanceConfig) -> f32 {
    let tac = &balance.ai.missions;
    match mission {
        SquadMission::DefendHome => tac.mission_hold_defend_sec,
        SquadMission::ContestBeacon { .. } => tac.mission_hold_beacon_sec,
        SquadMission::SiegeBase { .. } => tac.mission_hold_siege_sec,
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
        SquadMission::SiegeBase { target_id } => {
            mem.seen_bases.get(&target_id).map(|s| s.hp_ratio)
        }
        _ => None,
    }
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
    let range = balance.ai.missions.inner_ring_max_depth_range;
    range[0] + (range[1] - range[0]) * arch.character.risk_tolerance
}
