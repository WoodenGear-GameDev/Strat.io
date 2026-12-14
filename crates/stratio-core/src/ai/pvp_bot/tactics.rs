//! Тактика отряда PvP-бота: честная память тумана войны, 6 миссий отряда с гистерезисом,
//! оценка боевой мощи (`win_ratio`), локальное отступление, отзыв из нижнего кольца и автоподкрепление.
//! Опирается на docs/architecture.md §9 и balance/ai.toml (`[tactics]`).

use std::collections::HashMap;
use std::f32::consts::TAU;

use crate::building::{BuildingKind, SlotId};
use crate::combat;
use crate::config::{BalanceConfig, BotArchetypeConfig};
use crate::drone::{Drone, DroneKind, SquadOrder, SquadTarget};
use crate::movement::{self, VisionArea};
use crate::world::{GameCommand, PlayerBase, WorldState};

use super::BotMemory;

/// Консервативный минимум обороны Улья, чтобы бот не недооценивал Улей при неполном обзоре.
const HIVE_MIN_DEFENSE_POWER: f32 = 16.0;

/// Запись о замеченной базе в личной памяти тумана войны бота.
#[derive(Clone, Copy)]
pub struct SeenBase {
    pub x: f32,
    pub y: f32,
    pub hp_ratio: f32,
    pub turret_count: usize,
    pub defense_power: f32,
    pub has_shield: bool,
    pub is_hive: bool,
    pub age_sec: f32,
}

/// 6 миссий отряда PvP-бота.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SquadMission {
    DefendHome,
    ContestBeacon { attractor_id: u32 },
    SiegeBase { target_id: u32 },
    RaidHive { target_id: u32 },
    Scout,
    Rally,
}

/// Обновляет личную память тумана войны бота strictly по его текущим кругам обзора (`VisionArea`).
pub fn update_vision_memory(
    world: &WorldState,
    base: &PlayerBase,
    vision: &[VisionArea],
    mem: &mut BotMemory,
    dt_sec: f32,
    balance: &BalanceConfig,
) {
    let ttl = balance.ai.tactics.memory_ttl_sec;
    mem.seen_bases.retain(|&other_id, entry| {
        entry.age_sec += dt_sec;
        if entry.age_sec > ttl {
            return false;
        }
        // Если последняя известная точка попала в прямой обзор, а базы там уже нет — удаляем мгновенно.
        let spot_visible = is_point_visible(entry.x, entry.y, vision);
        if spot_visible {
            world.bases.get(&other_id).is_some_and(|b| {
                (b.x - entry.x).hypot(b.y - entry.y) <= movement::zone_radius(b.grid.hq_level(), balance) + 60.0
            })
        } else {
            true
        }
    });

    for (&other_id, other) in &world.bases {
        if other_id == base.id {
            continue;
        }
        let center_visible = is_point_visible(other.x, other.y, vision);
        let zr = movement::zone_radius(other.grid.hq_level(), balance);
        let edge_visible = center_visible
            || vision
                .iter()
                .any(|v| (other.x - v.x).hypot(other.y - v.y) <= v.radius + zr);
        if !edge_visible {
            continue;
        }

        if center_visible {
            let (hp_ratio, turret_count, defense_power) =
                estimate_base_defense(world, other, vision, balance);
            mem.seen_bases.insert(
                other_id,
                SeenBase {
                    x: other.x,
                    y: other.y,
                    hp_ratio,
                    turret_count,
                    defense_power,
                    has_shield: other.combat.has_shield(),
                    is_hive: other.is_hive(),
                    age_sec: 0.0,
                },
            );
        } else if let Some(existing) = mem.seen_bases.get_mut(&other_id) {
            // Частичный обзор края: освежаем время, не затирая известное число турелей и оборону.
            existing.age_sec = 0.0;
            existing.has_shield = other.combat.has_shield();
        } else {
            mem.seen_bases.insert(
                other_id,
                SeenBase {
                    x: other.x,
                    y: other.y,
                    hp_ratio: 1.0,
                    turret_count: 1,
                    defense_power: if other.is_hive() {
                        HIVE_MIN_DEFENSE_POWER
                    } else {
                        6.0
                    },
                    has_shield: other.combat.has_shield(),
                    is_hive: other.is_hive(),
                    age_sec: 0.0,
                },
            );
        }
    }
}

/// Выбирает до одной тактической команды отряда (`Squad`) за цикл.
pub fn pick_squad_action(
    world: &WorldState,
    base: &PlayerBase,
    vision: &[VisionArea],
    mem: &mut BotMemory,
    arch: &BotArchetypeConfig,
    balance: &BalanceConfig,
) -> Option<GameCommand> {
    let tac = &balance.ai.tactics;
    let ch = &arch.character;
    let my_drones: Vec<&Drone> = world.drones.items.iter().filter(|d| d.owner_id == base.id).collect();
    let squad_drones: Vec<&Drone> = my_drones
        .iter()
        .copied()
        .filter(|d| d.state.is_squad())
        .collect();
    let garrison_count = my_drones.len().saturating_sub(squad_drones.len());

    // 1. Принудительный отзыв из запретного нижнего кольца на Ядре `Lv2–3`.
    let min_border = movement::min_ring_border(base.grid.hq_level(), balance);
    if min_border > 0.0 && !squad_drones.is_empty() {
        let (sx, sy) = squad_centroid(&squad_drones, base);
        let max_depth = 80.0 + 220.0 * ch.risk_tolerance;
        if sx.hypot(sy) < min_border - max_depth {
            mem.mission = SquadMission::Rally;
            mem.mission_hold_sec = 2.0;
            if base.squad.auto_reinforce {
                return Some(GameCommand::SquadSetAutoReinforce { enabled: false });
            }
            return Some(GameCommand::SquadRecallHome);
        }
    }

    // 2. Проверка локального отступления отряда (`retreat_scan_radius = 320` px) и просадки армии.
    let finishing_hp = current_target_hp_ratio(world, mem);
    if !squad_drones.is_empty()
        && !matches!(mem.mission, SquadMission::DefendHome | SquadMission::Rally)
        && finishing_hp.is_none_or(|hp| hp >= tac.finish_no_retreat_hp)
    {
        let (sx, sy) = squad_centroid(&squad_drones, base);
        let my_power = drones_power(&squad_drones);
        let enemy_local_power = visible_enemy_power_near(world, base.id, sx, sy, tac.retreat_scan_radius, vision);
        let retreat_ratio = 1.45 + 0.55 * ch.aggression;
        let siege_depleted = matches!(
            mem.mission,
            SquadMission::SiegeBase { .. } | SquadMission::RaidHive { .. }
        ) && squad_drones.len() < 3;
        if enemy_local_power > my_power * retreat_ratio || siege_depleted {
            mem.mission = SquadMission::Rally;
            mem.mission_hold_sec = 2.0;
            if base.squad.auto_reinforce {
                return Some(GameCommand::SquadSetAutoReinforce { enabled: false });
            }
            return Some(GameCommand::SquadRecallHome);
        }
    }

    // 3. Выбор лучшей миссии с гистерезисом окон удержания.
    let emergency_defend = base.combat.last_attacked_sec < 2.0
        && finishing_hp.is_none_or(|hp| hp >= tac.finish_no_defend_hp);
    let desired = if emergency_defend {
        (SquadMission::DefendHome, 100.0)
    } else {
        evaluate_best_mission(world, base, &my_drones, mem, arch, balance)
    };

    let current_valid = is_mission_valid(world, base, mem.mission, &mem.seen_bases);
    let switch = if emergency_defend && mem.mission != SquadMission::DefendHome {
        true
    } else if !current_valid {
        true
    } else if desired.0 != mem.mission && mem.mission_hold_sec <= 0.0 {
        desired.1 >= mem.mission_score * tac.mission_switch_mult
    } else {
        false
    };

    if switch {
        mem.mission = desired.0;
        mem.mission_score = desired.1;
        mem.mission_hold_sec = mission_hold_duration(desired.0, balance);
        mem.last_order_age_sec = tac.order_antispam_sec;
    }

    // 4. Синхронизация флага `SquadSetAutoReinforce` (с проверкой пересечения запретного нижнего кольца).
    let want_reinforce = should_auto_reinforce(world, base, mem.mission, arch, balance);
    if base.squad.auto_reinforce != want_reinforce {
        return Some(GameCommand::SquadSetAutoReinforce {
            enabled: want_reinforce,
        });
    }

    // 5. Исполнение выбранной миссии (плюс слияние гарнизона при `garrison >= 4`, если `auto_reinforce` выкл.).
    let need_merge = !base.squad.auto_reinforce
        && !squad_drones.is_empty()
        && garrison_count >= 4
        && garrison_count >= squad_drones.len();
    execute_mission(world, base, mem, arch, balance, need_merge)
}

/// Оценивает все доступные миссии (`ContestBeacon`, `SiegeBase`, `RaidHive`, `Scout`, `Rally`).
fn evaluate_best_mission(
    world: &WorldState,
    base: &PlayerBase,
    my_drones: &[&Drone],
    mem: &BotMemory,
    arch: &BotArchetypeConfig,
    balance: &BalanceConfig,
) -> (SquadMission, f32) {
    let ch = &arch.character;
    let tac = &balance.ai.tactics;
    let hq_lv = base.grid.hq_level();
    let supply_cap = total_supply_cap(base, balance).max(1);
    let min_wave = if hq_lv == 1 {
        2usize
    } else {
        ((supply_cap as f32) * (0.65 - 0.30 * ch.aggression)).round().max(3.0) as usize
    };
    let in_field = my_drones.iter().any(|d| d.state.is_squad());
    let wave_ready = my_drones.len() >= min_wave || (in_field && my_drones.len() >= 2);
    let my_power = drones_power(my_drones);
    let has_ranged = my_drones.iter().any(|d| d.kind != DroneKind::Raider);

    let mut best = (SquadMission::Rally, 0.5_f32);
    if !mem.combat_ready && !in_field {
        return best;
    }

    // A. `ContestBeacon` (активный Аттрактор или `<= 15` с телеграфа).
    if wave_ready {
        for attr in &world.attractors.items {
            if attr.telegraph_remaining_sec > tac.beacon_telegraph_lead_sec {
                continue;
            }
            if hq_lv == 1 && !has_ranged && attr.hp >= attr.max_hp * 0.95 {
                continue;
            }
            let dist = (attr.x - base.x).hypot(attr.y - base.y);
            let ring_ok = hq_lv as u8 > attr.ring || attr.ring + 1 == hq_lv;
            if !ring_ok && dist > 1400.0 {
                continue;
            }
            let score = (4.5 + ch.opportunism * 2.5) / (1.0 + dist / 1200.0);
            if score > best.1 {
                best = (SquadMission::ContestBeacon { attractor_id: attr.id }, score);
            }
        }
    }

    // B. `SiegeBase` и `RaidHive` (рейд Улья строго на Lv1).
    if wave_ready && my_power > 0.0 {
        let win_threshold = 1.25 - 0.35 * ch.aggression;
        for (&target_id, seen) in &mem.seen_bases {
            if seen.has_shield {
                continue;
            }
            if seen.is_hive && hq_lv != 1 {
                continue;
            }
            let dist = (seen.x - base.x).hypot(seen.y - base.y);
            let defense = if seen.is_hive {
                seen.defense_power.max(HIVE_MIN_DEFENSE_POWER)
            } else {
                seen.defense_power.max(3.0)
            };
            let threshold = if seen.is_hive && seen.hp_ratio < 0.85 {
                win_threshold * 0.75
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
            if score > best.1 {
                best = (mission, score);
            }
        }
    }

    // C. `Scout` — если армия есть, но выгодной боевой цели не видно.
    let can_scout = wave_ready || (arch.role.turret_share >= 0.70 && !my_drones.is_empty());
    if can_scout && best.1 < 1.6 {
        best = (SquadMission::Scout, 1.5);
    }

    best
}

/// Преобразует активную миссию в конкретную команду `GameCommand` (с анти-спамом).
fn execute_mission(
    world: &WorldState,
    base: &PlayerBase,
    mem: &mut BotMemory,
    arch: &BotArchetypeConfig,
    balance: &BalanceConfig,
    force_resend: bool,
) -> Option<GameCommand> {
    let tac = &balance.ai.tactics;
    match mem.mission {
        SquadMission::DefendHome | SquadMission::Rally => {
            if !matches!(base.squad.order, SquadOrder::None) {
                return Some(GameCommand::SquadRecallHome);
            }
            None
        }
        SquadMission::ContestBeacon { attractor_id } => {
            let attr = world.attractors.items.iter().find(|a| a.id == attractor_id)?;
            issue_point_order(base, mem, attr.x, attr.y, tac, force_resend)
        }
        SquadMission::SiegeBase { target_id } | SquadMission::RaidHive { target_id } => {
            let is_hive = matches!(mem.mission, SquadMission::RaidHive { .. });
            if let Some(target_base) = world.bases.get(&target_id)
                && let Some(slot) = pick_target_module(target_base, arch, is_hive, base, world)
            {
                let already = matches!(
                    base.squad.order,
                    SquadOrder::Active {
                        target: SquadTarget::Entity {
                            target_player_id,
                            slot: cur_slot,
                            ..
                        },
                        ..
                    } if target_player_id == target_id && cur_slot == slot
                );
                if already && !force_resend && mem.last_order_age_sec < tac.order_antispam_sec {
                    return None;
                }
                mem.last_order_age_sec = 0.0;
                return Some(GameCommand::SquadOrderEntity {
                    target_player_id: target_id,
                    slot,
                });
            }
            let seen = mem.seen_bases.get(&target_id)?;
            issue_point_order(base, mem, seen.x, seen.y, tac, force_resend)
        }
        SquadMission::Scout => {
            let (sx, sy) = pick_scout_point(world, base, mem, arch, balance);
            issue_point_order(base, mem, sx, sy, tac, force_resend)
        }
    }
}

fn issue_point_order(
    base: &PlayerBase,
    mem: &mut BotMemory,
    x: f32,
    y: f32,
    tac: &crate::config::BotTacticsConfig,
    force_resend: bool,
) -> Option<GameCommand> {
    if !force_resend
        && let SquadOrder::Active {
            target: SquadTarget::Point { x: cx, y: cy },
            ..
        } = base.squad.order
        && (cx - x).hypot(cy - y) < tac.order_antispam_dist
        && mem.last_order_age_sec < tac.order_antispam_sec
    {
        return None;
    }
    mem.last_order_age_sec = 0.0;
    Some(GameCommand::SquadOrderPoint { x, y })
}

/// Приоритеты модулей при осаде: Ядро `< 35%`, `node_sniper` (Узлы/Генераторы), Улей (`Турель > Ядро > Генератор`),
/// остальные (`Казарма > Движок > Турель > Узел > Ядро`).
fn pick_target_module(
    target: &PlayerBase,
    arch: &BotArchetypeConfig,
    is_hive: bool,
    me: &PlayerBase,
    world: &WorldState,
) -> Option<SlotId> {
    let hq = target
        .grid
        .buildings()
        .iter()
        .find(|(_, b)| b.kind == BuildingKind::Hq);
    if let Some((&hq_slot, b)) = hq
        && b.max_hp > 0.0
        && b.hp / b.max_hp < 0.35
    {
        return Some(hq_slot);
    }

    let raiders_majority = {
        let mut raiders = 0usize;
        let mut total = 0usize;
        for d in &world.drones.items {
            if d.owner_id == me.id {
                total += 1;
                if d.kind == DroneKind::Raider {
                    raiders += 1;
                }
            }
        }
        total > 0 && raiders * 2 > total
    };

    target
        .grid
        .buildings()
        .iter()
        .min_by_key(|(_, b)| {
            if is_hive {
                match b.kind {
                    BuildingKind::Turret => 0,
                    BuildingKind::Hq => 1,
                    BuildingKind::Generator => 2,
                    BuildingKind::Barracks => 3,
                    _ => 4,
                }
            } else if arch.role.prefer_node_snipe {
                if raiders_majority {
                    match b.kind {
                        BuildingKind::Generator => 0,
                        BuildingKind::Node => 1,
                        BuildingKind::Barracks => 2,
                        BuildingKind::Engine => 3,
                        _ => 4,
                    }
                } else {
                    match b.kind {
                        BuildingKind::Node => 0,
                        BuildingKind::Generator => 1,
                        BuildingKind::Barracks => 2,
                        BuildingKind::Engine => 3,
                        _ => 4,
                    }
                }
            } else {
                match b.kind {
                    BuildingKind::Barracks => 0,
                    BuildingKind::Engine => 1,
                    BuildingKind::Turret => 2,
                    BuildingKind::Node => 3,
                    BuildingKind::Hq => 4,
                    BuildingKind::Generator => 5,
                }
            }
        })
        .map(|(&slot, _)| slot)
}

/// Выбирает точку разведки: (1) красный туман боя, (2) Топ-3 в своём кольце (без записи в `SeenBase`),
/// (3) последовательный обход своего кольца по кругу.
fn pick_scout_point(
    world: &WorldState,
    base: &PlayerBase,
    mem: &mut BotMemory,
    arch: &BotArchetypeConfig,
    balance: &BalanceConfig,
) -> (f32, f32) {
    let min_r = movement::min_ring_border(base.grid.hq_level(), balance);
    let max_r = match base.grid.hq_level() {
        1 => balance.world.ring1_radius,
        2 => balance.world.ring2_radius,
        _ => balance.world.map_radius - 160.0,
    };

    if arch.character.opportunism >= 0.55
        && let Some(spot) = world.combat.red_fog.iter().find(|s| {
            let r = s.x.hypot(s.y);
            r >= min_r && r <= max_r
        })
    {
        return (spot.x, spot.y);
    }

    // Координаты лидера Топ-3 в своём кольце (напрямую, не засоряя `SeenBase`).
    let mut ranked: Vec<&PlayerBase> = world
        .bases
        .values()
        .filter(|b| !b.is_hive() && b.id != base.id && b.score >= balance.world.minimap_leader_min_score)
        .collect();
    ranked.sort_by(|a, b| b.score.total_cmp(&a.score));
    for leader in ranked.into_iter().take(3) {
        let r = leader.x.hypot(leader.y);
        if r >= min_r && r <= max_r && !leader.combat.has_shield() {
            return (leader.x, leader.y);
        }
    }

    mem.scout_angle = (mem.scout_angle + 0.95).rem_euclid(TAU);
    let radius = if arch.role.prefer_border_camp && min_r > 0.0 {
        min_r + 120.0
    } else {
        movement::equilibrium_radius(base.grid.hq_level(), balance)
    };
    (radius * mem.scout_angle.cos(), radius * mem.scout_angle.sin())
}

fn should_auto_reinforce(
    world: &WorldState,
    base: &PlayerBase,
    mission: SquadMission,
    arch: &BotArchetypeConfig,
    balance: &BalanceConfig,
) -> bool {
    if !arch.role.uses_reinforce {
        return false;
    }
    let target_pos = match mission {
        SquadMission::SiegeBase { target_id } | SquadMission::RaidHive { target_id } => {
            world.bases.get(&target_id).map(|b| (b.x, b.y))
        }
        SquadMission::ContestBeacon { attractor_id } => world
            .attractors.items
            .iter()
            .find(|a| a.id == attractor_id && a.is_active())
            .map(|a| (a.x, a.y)),
        _ => None,
    };
    let Some((tx, ty)) = target_pos else {
        return false;
    };
    let min_border = movement::min_ring_border(base.grid.hq_level(), balance);
    if min_border <= 0.0 {
        return true;
    }
    // Проверяем, что прямой отрезок `(base -> target)` не пересекает запретное нижнее кольцо.
    !segment_enters_inner_circle(base.x, base.y, tx, ty, min_border)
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
    let cx = ax + dx * t;
    let cy = ay + dy * t;
    cx.hypot(cy) < radius
}

fn is_mission_valid(
    world: &WorldState,
    base: &PlayerBase,
    mission: SquadMission,
    seen_bases: &HashMap<u32, SeenBase>,
) -> bool {
    match mission {
        SquadMission::DefendHome => base.combat.last_attacked_sec < 4.0,
        SquadMission::ContestBeacon { attractor_id } => {
            world.attractors.items.iter().any(|a| a.id == attractor_id)
        }
        SquadMission::SiegeBase { target_id } => {
            seen_bases.get(&target_id).is_some_and(|s| !s.has_shield)
        }
        SquadMission::RaidHive { target_id } => {
            base.grid.hq_level() == 1 && seen_bases.contains_key(&target_id)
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
        SquadMission::Scout => tac.mission_hold_scout_sec,
        SquadMission::Rally => 2.0,
    }
}

fn current_target_hp_ratio(world: &WorldState, mem: &BotMemory) -> Option<f32> {
    match mem.mission {
        SquadMission::ContestBeacon { attractor_id } => world
            .attractors.items
            .iter()
            .find(|a| a.id == attractor_id && a.max_hp > 0.0)
            .map(|a| a.hp / a.max_hp),
        SquadMission::SiegeBase { target_id } | SquadMission::RaidHive { target_id } => {
            mem.seen_bases.get(&target_id).map(|s| s.hp_ratio)
        }
        _ => None,
    }
}

fn estimate_base_defense(
    world: &WorldState,
    other: &PlayerBase,
    vision: &[VisionArea],
    balance: &BalanceConfig,
) -> (f32, usize, f32) {
    let mut hp_sum = 0.0_f32;
    let mut max_hp_sum = 0.0_f32;
    let mut turret_count = 0usize;
    let mut power = 0.0_f32;

    for (&slot, b) in other.grid.buildings() {
        hp_sum += b.hp;
        max_hp_sum += b.max_hp;
        let (bx, by) = combat::building_world_pos(other, slot, balance.world.hex_size);
        if !is_point_visible(bx, by, vision) {
            continue;
        }
        if b.kind == BuildingKind::Turret {
            turret_count += 1;
            power += match b.level {
                1 => 4.0,
                2 => 7.5,
                _ => 12.0,
            };
        } else if b.kind == BuildingKind::Hq {
            power += b.level as f32 * 2.0;
        }
    }

    let zr = movement::zone_radius(other.grid.hq_level(), balance) + 220.0;
    for d in &world.drones.items {
        if d.owner_id == other.id
            && (d.x - other.x).hypot(d.y - other.y) <= zr
            && is_point_visible(d.x, d.y, vision)
        {
            power += drone_power(d.kind);
        }
    }

    let hp_ratio = if max_hp_sum > 0.0 {
        hp_sum / max_hp_sum
    } else {
        1.0
    };
    (hp_ratio, turret_count, power)
}

fn visible_enemy_power_near(
    world: &WorldState,
    my_id: u32,
    x: f32,
    y: f32,
    radius: f32,
    vision: &[VisionArea],
) -> f32 {
    let mut total = 0.0_f32;
    for d in &world.drones.items {
        if d.owner_id != my_id
            && (d.x - x).hypot(d.y - y) <= radius
            && is_point_visible(d.x, d.y, vision)
        {
            total += drone_power(d.kind);
        }
    }
    total
}

fn drones_power(drones: &[&Drone]) -> f32 {
    drones.iter().map(|d| drone_power(d.kind)).sum()
}

fn drone_power(kind: DroneKind) -> f32 {
    match kind {
        DroneKind::Raider => 1.0,
        DroneKind::Shooter => 2.2,
        DroneKind::Titan => 6.5,
    }
}

fn total_supply_cap(base: &PlayerBase, balance: &BalanceConfig) -> usize {
    let mut cap = 0usize;
    for b in base.grid.buildings().values() {
        if b.kind == BuildingKind::Barracks {
            cap += balance.buildings.level(BuildingKind::Barracks, b.level).supply_cap as usize;
        }
    }
    cap
}

fn squad_centroid(drones: &[&Drone], fallback: &PlayerBase) -> (f32, f32) {
    if drones.is_empty() {
        return (fallback.x, fallback.y);
    }
    let n = drones.len() as f32;
    let sx: f32 = drones.iter().map(|d| d.x).sum();
    let sy: f32 = drones.iter().map(|d| d.y).sum();
    (sx / n, sy / n)
}

pub fn is_point_visible(x: f32, y: f32, vision: &[VisionArea]) -> bool {
    vision
        .iter()
        .any(|v| (x - v.x).hypot(y - v.y) <= v.radius)
}
