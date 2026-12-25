//! Чистый навигатор базы PvP-бота: не решает, КУДА лететь (этим занимается `positioning.rs`),
//! а только прокладывает оптимальный шаг к `mem.move_goal` — выбирает между `BaseTeleport`
//! (прямым или промежуточным в сторону цели) и `BaseOrder` на Движках с веерным обходом врагов
//! и соблюдением `safe_ring_margin`.

use std::f32::consts::TAU;

use crate::arena;
use crate::command::GameCommand;
use crate::config::BalanceConfig;
use crate::movement::{self, BaseDisk};
use crate::world::{BaseMotion, PlayerBase};
use stratio_types::OrderTarget;

use super::memory::{BaseGoalKind, BaseMoveGoal, BotMemory, EnergyBudget};
use super::perception::{BotView, Point};
use super::positioning;

/// Углы веерного поиска шага на Движках (в радианах от прямого вектора к цели).
const NAV_ANGLE_OFFSETS: [f32; 5] = [0.0, 0.45, -0.45, 0.90, -0.90];
/// Минимальный выигрыш в дистанции (px), ради которого имеет смысл делать промежуточный ТП.
const INTERMEDIATE_TP_MIN_GAIN_PX: f32 = 250.0;

/// Кандидат точки телепортации с интегральной оценкой качества.
struct TeleportCandidate {
    pos: Point,
    score: f32,
}

/// Делает один навигационный шаг (`BaseTeleport` или `BaseOrder`) к `mem.move_goal`.
/// Параметр `urgent_only` разделяет срочный побег (до турелей) и обычное позиционирование (после турелей).
pub fn step_towards_goal(
    view: &BotView<'_>,
    mem: &mut BotMemory,
    budget: &EnergyBudget,
    urgent_only: bool,
    rng_seed: &mut u64,
    balance: &BalanceConfig,
) -> Option<GameCommand> {
    let goal = mem.move_goal?;
    if goal.spend_all_energy != urgent_only {
        return None;
    }

    let base = view.me;
    if matches!(base.motion, BaseMotion::Teleporting { .. }) {
        return None;
    }

    let dist = (goal.target.x - base.x).hypot(goal.target.y - base.y);
    if dist <= goal.stop_dist {
        mem.move_goal = None;
        return None;
    }

    let tac = &balance.ai.tactics;
    let speed = movement::base_move_speed(&base.grid, balance);
    let can_tp = mem.teleport_cooldown_sec <= 0.0;
    let reserve = if goal.spend_all_energy {
        0.0
    } else {
        dynamic_attack_tp_reserve(budget, balance)
    };

    // 1. Телепорт в приоритете: при срочном побеге без приоритета Движков,
    // либо при обычном переезде вне боя, если Движков нет или ехать дольше `tp_vs_move_max_sec`.
    let want_tp_first = if goal.spend_all_energy {
        !goal.prefer_engines
    } else if goal.prefer_engines {
        false
    } else {
        base.combat.last_attacked_sec >= tac.attack_tp_calm_sec
            && (speed <= 1.0 || dist / speed > tac.tp_vs_move_max_sec)
    };

    if can_tp
        && want_tp_first
        && let Some(cmd) = pick_teleport_step(view, mem, goal, dist, reserve, rng_seed, balance)
    {
        mem.teleport_cooldown_sec = balance.ai.pacing.teleport_cooldown_sec;
        return Some(cmd);
    }

    // 2. Движение на Движках с веерным обходом известных баз и соблюдением границы кольца.
    let min_speed = if goal.kind == BaseGoalKind::Escape {
        tac.kite_min_speed
    } else {
        tac.attack_move_min_speed
    };
    if speed >= min_speed {
        let my_zr = arena::zone_radius(base.grid.hq_level(), balance);
        let min_r = arena::min_ring_border(base.grid.hq_level(), balance);
        let safe_min_r = if min_r > 0.0 {
            min_r + positioning::safe_ring_margin(base, my_zr, balance)
        } else {
            0.0
        };
        let max_r = balance.world.map_radius - my_zr - 40.0;
        let step_pt = pick_nav_move_point(
            base,
            mem,
            goal,
            dist,
            safe_min_r,
            max_r,
            tac.kite_step_px,
        );
        if let Some(cmd) = issue_move_if_far(base, step_pt, tac.move_antispam_dist) {
            return Some(cmd);
        }
    }

    // 3. Фоллбэк: если срочный побег планировал уехать на Движках, но шаг не удался — прыгаем ТП.
    if can_tp
        && goal.spend_all_energy
        && goal.prefer_engines
        && let Some(cmd) = pick_teleport_step(view, mem, goal, dist, 0.0, rng_seed, balance)
    {
        mem.teleport_cooldown_sec = balance.ai.pacing.teleport_cooldown_sec;
        return Some(cmd);
    }

    None
}

/// Подбирает прямой или промежуточный Гиперпрыжок в сторону `goal.target` через `movement::can_teleport_to`.
fn pick_teleport_step(
    view: &BotView<'_>,
    mem: &BotMemory,
    goal: BaseMoveGoal,
    cur_dist: f32,
    reserve: f32,
    rng_seed: &mut u64,
    balance: &BalanceConfig,
) -> Option<GameCommand> {
    let base = view.me;
    let jitter = balance.ai.tactics.teleport_jitter_px;
    let known_disks = collect_known_enemy_disks(view, mem, balance);

    // Попытка 1: прямой прыжок в конечную точку (для неэкстренных целей и открытого побега).
    if !goal.spend_all_energy {
        let direct = Point {
            x: goal.target.x + (arena::next_unit_f32(rng_seed) - 0.5) * jitter,
            y: goal.target.y + (arena::next_unit_f32(rng_seed) - 0.5) * jitter,
        };
        if let Some(cmd) = try_teleport_cmd(view, direct, reserve, &known_disks, balance) {
            return Some(cmd);
        }
    }

    // Попытка 2: промежуточный прыжок по открытым точкам (свои дроны + 8 лучей на краю обзора).
    let mut candidates: Vec<Point> = Vec::new();
    for d in &view.my_drones {
        let dist = (d.pos.x - base.x).hypot(d.pos.y - base.y);
        if (400.0..=900.0).contains(&dist) {
            candidates.push(d.pos);
        }
    }
    let base_vis = view
        .vision
        .first()
        .map_or(400.0, |v| (v.radius - 40.0).max(200.0));
    for i in 0..8 {
        let ang = (i as f32) * (TAU / 8.0);
        candidates.push(Point {
            x: base.x + ang.cos() * base_vis,
            y: base.y + ang.sin() * base_vis,
        });
    }

    let mut best: Option<TeleportCandidate> = None;
    for cand in candidates {
        let pt = Point {
            x: cand.x + (arena::next_unit_f32(rng_seed) - 0.5) * jitter,
            y: cand.y + (arena::next_unit_f32(rng_seed) - 0.5) * jitter,
        };
        if try_teleport_cmd(view, pt, reserve, &known_disks, balance).is_none() {
            continue;
        }
        let dist_to_goal = (goal.target.x - pt.x).hypot(goal.target.y - pt.y);
        let score = if goal.spend_all_energy {
            // При побеге главное — дистанция до всех угроз, плюс небольшой бонус за вектор к области отхода.
            min_dist_to_known_threats(view, mem, pt) - dist_to_goal * 0.25
        } else {
            // При обычном переезде прыжок обязан существенно приблизить нас к цели.
            if dist_to_goal + INTERMEDIATE_TP_MIN_GAIN_PX >= cur_dist {
                continue;
            }
            -dist_to_goal
        };
        if best.as_ref().is_none_or(|prev| score > prev.score) {
            best = Some(TeleportCandidate { pos: pt, score });
        }
    }
    best.map(|c| GameCommand::BaseTeleport {
        x: c.pos.x,
        y: c.pos.y,
    })
}

/// Веерный выбор следующей точки на Движках в сторону `goal.target` с обходом чужих баз и границ кольца.
fn pick_nav_move_point(
    base: &PlayerBase,
    mem: &BotMemory,
    goal: BaseMoveGoal,
    dist_to_goal: f32,
    safe_min_r: f32,
    max_r: f32,
    kite_step_px: f32,
) -> Point {
    let dir_angle = (goal.target.y - base.y).atan2(goal.target.x - base.x);
    let step = dist_to_goal.min(kite_step_px);
    let ignore_base_id = match goal.kind {
        BaseGoalKind::AttackBase(id) => Some(id),
        _ => None,
    };

    let mut best = goal.target;
    let mut best_score = f32::NEG_INFINITY;
    for off in NAV_ANGLE_OFFSETS {
        let ang = dir_angle + off;
        let pt = Point {
            x: base.x + ang.cos() * step,
            y: base.y + ang.sin() * step,
        };
        let r = pt.x.hypot(pt.y);
        if r < safe_min_r || r > max_r {
            continue;
        }
        let min_enemy_dist = min_dist_to_known_bases(mem, pt, ignore_base_id).min(700.0);
        // При побеге приоритет — уйти подальше от баз; при переезде — идти по прямой, но объезжать вплотную.
        let obstacle_weight = if goal.kind == BaseGoalKind::Escape {
            1.0
        } else {
            0.45
        };
        let score = min_enemy_dist * obstacle_weight - off.abs() * 140.0;
        if score > best_score {
            best_score = score;
            best = pt;
        }
    }
    best
}

/// Проверяет бюджет и валидность точки `pt` для `BaseTeleport`.
fn try_teleport_cmd(
    view: &BotView<'_>,
    pt: Point,
    reserve: f32,
    known_disks: &[BaseDisk],
    balance: &BalanceConfig,
) -> Option<GameCommand> {
    let base = view.me;
    let cost = movement::teleport_cost(&base.grid, base.x, base.y, pt.x, pt.y, balance);
    (base.economy.energy() >= cost + reserve
        && movement::can_teleport_to(
            base.id,
            &base.grid,
            pt.x,
            pt.y,
            &view.vision,
            known_disks,
            balance,
        ))
    .then_some(GameCommand::BaseTeleport { x: pt.x, y: pt.y })
}

/// Динамический остаток энергии после атакующего/позиционного ТП: `attack_tp_post_turret_sec`
/// огня турелей плюс `50%` оценочной цены защитного побега на `Lv2+`.
fn dynamic_attack_tp_reserve(budget: &EnergyBudget, balance: &BalanceConfig) -> f32 {
    budget.turret_eps * balance.ai.tactics.attack_tp_post_turret_sec + budget.escape_tp_cost * 0.5
}

/// Собирает известные боту диски чужих баз (из `view.visible_bases` и памяти `mem.seen_bases`)
/// для честной проверки клиренсов в `movement::can_teleport_to`.
fn collect_known_enemy_disks(
    view: &BotView<'_>,
    mem: &BotMemory,
    balance: &BalanceConfig,
) -> Vec<BaseDisk> {
    let mut disks = Vec::with_capacity(view.visible_bases.len() + mem.seen_bases.len());
    for vb in &view.visible_bases {
        disks.push(BaseDisk {
            owner_id: vb.id,
            x: vb.pos.x,
            y: vb.pos.y,
            radius: vb.zone_radius,
        });
    }
    for (&id, seen) in &mem.seen_bases {
        if view.visible_bases.iter().any(|vb| vb.id == id) {
            continue;
        }
        disks.push(BaseDisk {
            owner_id: id,
            x: seen.pos.x,
            y: seen.pos.y,
            radius: arena::zone_radius(seen.hq_level, balance),
        });
    }
    disks
}

/// Минимальная дистанция от точки `pt` до ближайшей известной базы или видимого вражеского дрона.
fn min_dist_to_known_threats(view: &BotView<'_>, mem: &BotMemory, pt: Point) -> f32 {
    let mut min_dist = min_dist_to_known_bases(mem, pt, None);
    for d in &view.enemy_drones {
        min_dist = min_dist.min((pt.x - d.pos.x).hypot(pt.y - d.pos.y));
    }
    min_dist
}

fn min_dist_to_known_bases(mem: &BotMemory, pt: Point, ignore_id: Option<u32>) -> f32 {
    mem.seen_bases
        .iter()
        .filter(|&(&id, _)| ignore_id != Some(id))
        .map(|(_, seen)| (pt.x - seen.pos.x).hypot(pt.y - seen.pos.y))
        .fold(f32::INFINITY, f32::min)
}

fn issue_move_if_far(base: &PlayerBase, pt: Point, antispam_dist: f32) -> Option<GameCommand> {
    if let BaseMotion::Order {
        target: OrderTarget::Point { x: mx, y: my },
        ..
    } = base.motion
        && (mx - pt.x).hypot(my - pt.y) < antispam_dist
    {
        return None;
    }
    Some(GameCommand::BaseOrder(Some(OrderTarget::Point {
        x: pt.x,
        y: pt.y,
    })))
}
