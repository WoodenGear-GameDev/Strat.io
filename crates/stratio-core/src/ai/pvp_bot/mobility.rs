//! Мобильность базы PvP-бота: `BaseMove` (кайт/отход, подлёт к Аттрактору, сближение),
//! `ClearFocus` при отходе/остановке и `BaseTeleport` (побег с приоритетом Движков, атакующий
//! прыжок с динамическим запасом энергии и позиционный прыжок `border_bully`).
//! Работает строго поверх `&BotView` и `mem.seen_bases` (без доступа к `&WorldState`).

use std::f32::consts::TAU;

use crate::building::BuildingKind;
use crate::config::{BalanceConfig, BotArchetypeConfig};
use crate::drone::DroneKind;
use crate::movement::{self, BaseMotion};
use crate::world::{GameCommand, PlayerBase};

use super::perception::{self, BotView, Point, VisibleBase};
use super::{BotMemory, next_unit_f32};

/// Углы веерного поиска точки кайта (в радианах от направления прочь от угрозы).
const KITE_ANGLE_OFFSETS: [f32; 5] = [0.0, 0.45, -0.45, 0.90, -0.90];

/// Кандидат точки побега для Гиперпрыжка с минимальной дистанцией до известных врагов.
struct EscapeCandidate {
    pos: Point,
    min_enemy_dist: f32,
}

/// Защитный побег, атакующий турель-дроп или позиционный прыжок `border_bully` (`BaseTeleport`).
pub fn pick_teleport(
    view: &BotView<'_>,
    mem: &BotMemory,
    arch: &BotArchetypeConfig,
    rng_seed: &mut u64,
    balance: &BalanceConfig,
) -> Option<GameCommand> {
    let base = view.me;
    if matches!(base.motion, BaseMotion::Teleporting { .. }) {
        return None;
    }

    let tac = &balance.ai.tactics;
    let speed = movement::base_move_speed(&base.grid, balance);
    let hq_ratio = hq_hp_ratio(base);
    let my_turrets = base.grid.count_kind(BuildingKind::Turret);
    let my_t_power = my_turret_power(base, balance);
    let my_zr = movement::zone_radius(base.grid.hq_level(), balance);

    // 1. Защитный побег (с приоритетом Движков, если база быстрая и Ядро ещё целое).
    let hp_range = tac.escape_hq_hp_range;
    let panic_threshold = hp_range[0] + (hp_range[1] - hp_range[0]) * arch.character.preservation;
    let stronger_close = view.visible_bases.iter().any(|vb| {
        !vb.is_hive
            && !vb.has_shield
            && (vb.pos.x - base.x).hypot(vb.pos.y - base.y)
                <= my_zr + tac.escape_stronger_scan_extra_px
            && vb.visible_turret_power > my_t_power * tac.attack_tp_power_mult_range[1]
    });
    let need_escape = (hq_ratio < panic_threshold || (stronger_close && hq_ratio < tac.escape_stronger_hp))
        && !(speed >= tac.escape_engine_min_speed && hq_ratio > tac.escape_engine_safe_hp);

    if need_escape {
        return pick_escape_point(view, mem, rng_seed, balance)
            .map(|pt| GameCommand::BaseTeleport { x: pt.x, y: pt.y });
    }

    // 2. Атакующий прыжок (`>= 2` турелей, `combat_ready`, динамический остаток энергии после прыжка).
    if my_turrets >= 2
        && mem.combat_ready
        && base.combat.last_attacked_sec >= balance.ai.tactics.attack_tp_calm_sec
    {
        let power_mult = if arch.role.turret_share >= 0.80 {
            tac.attack_tp_power_mult_range[0]
        } else {
            tac.attack_tp_power_mult_range[1]
        };
        let post_reserve = dynamic_attack_tp_reserve(base, balance);
        for vb in &view.visible_bases {
            if vb.is_hive || vb.has_shield {
                continue;
            }
            if my_turrets <= vb.visible_turret_count || my_t_power < vb.visible_turret_power * power_mult {
                continue;
            }
            let dist = (vb.pos.x - base.x).hypot(vb.pos.y - base.y);
            if speed > 1.0 && dist / speed <= tac.tp_vs_move_max_sec {
                continue;
            }
            let stand_off = my_zr + vb.zone_radius + balance.world.teleport_zone_clearance + 14.0;
            let angle = (base.y - vb.pos.y).atan2(base.x - vb.pos.x);
            let jitter = tac.teleport_jitter_px;
            let pt = Point {
                x: vb.pos.x + angle.cos() * stand_off + (next_unit_f32(rng_seed) - 0.5) * jitter,
                y: vb.pos.y + angle.sin() * stand_off + (next_unit_f32(rng_seed) - 0.5) * jitter,
            };
            let cost = movement::teleport_cost(&base.grid, base.x, base.y, pt.x, pt.y, balance);
            if perception::is_point_visible(pt.x, pt.y, &view.vision, 0.0)
                && base.economy.energy >= cost + post_reserve
                && is_clear_of_known_bases(view, mem, pt, my_zr, balance)
            {
                return Some(GameCommand::BaseTeleport { x: pt.x, y: pt.y });
            }
        }
    }

    // 3. `border_bully`: прыжок к внутренней границе своего кольца на `Lv2+`.
    let min_r = movement::min_ring_border(base.grid.hq_level(), balance);
    if arch.role.prefer_border_camp && min_r > 0.0 && mem.combat_ready {
        if base.x.hypot(base.y) > min_r + 650.0 {
            let angle = base.y.atan2(base.x);
            let target_r = min_r + my_zr + 60.0;
            let pt = Point {
                x: target_r * angle.cos(),
                y: target_r * angle.sin(),
            };
            let cost = movement::teleport_cost(&base.grid, base.x, base.y, pt.x, pt.y, balance);
            let post_reserve = dynamic_attack_tp_reserve(base, balance);
            if perception::is_point_visible(pt.x, pt.y, &view.vision, 0.0)
                && base.economy.energy >= cost + post_reserve
                && is_clear_of_known_bases(view, mem, pt, my_zr, balance)
            {
                return Some(GameCommand::BaseTeleport { x: pt.x, y: pt.y });
            }
        }
    }
    None
}

/// Движение базы на Движках (`BaseMove`): (1) отход/кайт (+ `ClearFocus`), (2) Аттрактор, (3) сближение.
pub fn pick_move(
    view: &BotView<'_>,
    mem: &BotMemory,
    arch: &BotArchetypeConfig,
    balance: &BalanceConfig,
) -> Option<GameCommand> {
    let base = view.me;
    let speed = movement::base_move_speed(&base.grid, balance);
    let tac = &balance.ai.tactics;
    let my_turrets = base.grid.count_kind(BuildingKind::Turret);
    let my_t_power = my_turret_power(base, balance);
    let my_zr = movement::zone_radius(base.grid.hq_level(), balance);
    let min_r = movement::min_ring_border(base.grid.hq_level(), balance);
    let max_r = balance.world.map_radius - my_zr - 40.0;

    // 1. Отход и кайт (`speed >= kite_min_speed = 55`).
    if speed >= tac.kite_min_speed {
        if let Some(threat) = find_visible_threat(view, my_t_power, speed, arch, balance) {
            if base.combat.manual_focus.is_some() {
                return Some(GameCommand::ClearFocus);
            }
            let away_angle = (base.y - threat.y).atan2(base.x - threat.x);
            let pt = pick_best_kite_point(view, mem, away_angle, min_r, max_r, tac.kite_step_px);
            return issue_move_if_far(base, pt, tac.move_antispam_dist);
        }
        if !mem.combat_ready {
            return base.combat.manual_focus.map(|_| GameCommand::ClearFocus);
        }
    }

    if speed < tac.attack_move_min_speed || my_turrets < 2 || !mem.combat_ready {
        return None;
    }

    // 2. Подлёт к Аттрактору (включая телеграф `<= 15` с), если рядом нет более сильной видимой базы.
    for attr in &view.attractors {
        if attr.telegraph_remaining_sec > tac.beacon_telegraph_lead_sec {
            continue;
        }
        let dist = (attr.pos.x - base.x).hypot(attr.pos.y - base.y);
        if dist > tac.attractor_move_max_dist {
            continue;
        }
        let rival_near = view.visible_bases.iter().any(|vb| {
            !vb.is_hive
                && (vb.pos.x - attr.pos.x).hypot(vb.pos.y - attr.pos.y) <= 440.0
                && vb.visible_turret_power >= my_t_power
        });
        if rival_near {
            continue;
        }
        // Подлетаем так, чтобы передние и фланговые турели (`range = 280–340`) уверенно доставали до маяка.
        let desired_dist = my_zr + tac.attractor_stop_extra_px;
        if dist > desired_dist + 35.0 {
            let angle = (base.y - attr.pos.y).atan2(base.x - attr.pos.x);
            let pt = Point {
                x: attr.pos.x + angle.cos() * desired_dist,
                y: attr.pos.y + angle.sin() * desired_dist,
            };
            return issue_move_if_far(base, pt, tac.move_antispam_dist);
        }
    }

    // 3. Сближение с более слабой видимой базой без щита (не Улей).
    let mut best_enemy: Option<&VisibleBase> = None;
    let mut best_dist = f32::INFINITY;
    for vb in &view.visible_bases {
        if vb.is_hive || vb.has_shield {
            continue;
        }
        if my_turrets <= vb.visible_turret_count
            || my_t_power <= vb.visible_turret_power * tac.attack_move_power_mult
        {
            continue;
        }
        let dist = (vb.pos.x - base.x).hypot(vb.pos.y - base.y);
        if dist <= tac.enemy_move_max_dist && dist < best_dist {
            best_dist = dist;
            best_enemy = Some(vb);
        }
    }
    if let Some(enemy) = best_enemy {
        // Останавливаемся у границы физического скольжения баз (`teleport_zone_clearance + enemy_stop_extra_px`),
        // чтобы в радиус огня турелей попадали и модули, и Ядро врага.
        let stop_dist = my_zr
            + enemy.zone_radius
            + balance.world.teleport_zone_clearance
            + tac.enemy_stop_extra_px;
        if best_dist > stop_dist + 25.0 {
            let angle = (base.y - enemy.pos.y).atan2(base.x - enemy.pos.x);
            let pt = Point {
                x: enemy.pos.x + angle.cos() * stop_dist,
                y: enemy.pos.y + angle.sin() * stop_dist,
            };
            return issue_move_if_far(base, pt, tac.move_antispam_dist);
        }
    }
    None
}

/// Динамический остаток энергии после атакующего ТП: `attack_tp_post_turret_sec` огня турелей
/// плюс `50%` оценочной цены защитного побега на `Lv2+` (по §3.2 ревью).
fn dynamic_attack_tp_reserve(base: &PlayerBase, balance: &BalanceConfig) -> f32 {
    let mut turret_eps = 0.0_f32;
    for b in base.grid.buildings().values() {
        if let Some(mode) = b.turret_mode() {
            let stats = balance.combat.turret_level_stats(mode, b.level);
            turret_eps += stats.shot_cost * stats.fire_rate;
        }
    }
    let turret_part = turret_eps * balance.ai.tactics.attack_tp_post_turret_sec;
    let escape_part = if base.grid.hq_level() >= 2 {
        let est_dist = balance.ai.base_build.escape_tp_estimate_dist_px;
        movement::teleport_cost(&base.grid, base.x, base.y, base.x + est_dist, base.y, balance) * 0.5
    } else {
        0.0
    };
    turret_part + escape_part
}

fn pick_escape_point(
    view: &BotView<'_>,
    mem: &BotMemory,
    rng_seed: &mut u64,
    balance: &BalanceConfig,
) -> Option<Point> {
    let base = view.me;
    let my_zr = movement::zone_radius(base.grid.hq_level(), balance);
    let min_r = movement::min_ring_border(base.grid.hq_level(), balance);
    let max_r = balance.world.map_radius - my_zr - 40.0;
    let jitter = balance.ai.tactics.teleport_jitter_px;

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

    let mut best: Option<EscapeCandidate> = None;
    for cand in candidates {
        let pt = Point {
            x: cand.x + (next_unit_f32(rng_seed) - 0.5) * jitter,
            y: cand.y + (next_unit_f32(rng_seed) - 0.5) * jitter,
        };
        let r = pt.x.hypot(pt.y);
        if r < min_r + 20.0 || r > max_r {
            continue;
        }
        if !perception::is_point_visible(pt.x, pt.y, &view.vision, 0.0)
            || !is_clear_of_known_bases(view, mem, pt, my_zr, balance)
        {
            continue;
        }
        let cost = movement::teleport_cost(&base.grid, base.x, base.y, pt.x, pt.y, balance);
        if base.economy.energy < cost {
            continue;
        }
        let min_enemy_dist = min_dist_to_known_bases(view, mem, pt);
        if best.as_ref().is_none_or(|prev| min_enemy_dist > prev.min_enemy_dist) {
            best = Some(EscapeCandidate {
                pos: pt,
                min_enemy_dist,
            });
        }
    }
    best.map(|c| c.pos)
}

fn find_visible_threat(
    view: &BotView<'_>,
    my_t_power: f32,
    speed: f32,
    arch: &BotArchetypeConfig,
    balance: &BalanceConfig,
) -> Option<Point> {
    let base = view.me;
    let tac = &balance.ai.tactics;
    let my_zr = movement::zone_radius(base.grid.hq_level(), balance);
    for vb in &view.visible_bases {
        if !vb.has_shield
            && (vb.pos.x - base.x).hypot(vb.pos.y - base.y)
                <= my_zr + tac.kite_threat_base_extra_px
            && vb.visible_turret_power > my_t_power
        {
            return Some(vb.pos);
        }
    }
    if speed >= 120.0 || arch.character.preservation >= 0.40 {
        for d in &view.enemy_drones {
            if (d.pos.x - base.x).hypot(d.pos.y - base.y)
                <= my_zr + tac.kite_threat_drone_extra_px
                && (d.kind == DroneKind::Titan
                    || base.combat.last_attacked_sec < tac.attack_tp_calm_sec)
            {
                return Some(d.pos);
            }
        }
    }
    None
}

fn pick_best_kite_point(
    view: &BotView<'_>,
    mem: &BotMemory,
    away_angle: f32,
    min_r: f32,
    max_r: f32,
    kite_step_px: f32,
) -> Point {
    let base = view.me;
    let mut best = Point { x: base.x, y: base.y };
    let mut best_score = f32::NEG_INFINITY;
    for off in KITE_ANGLE_OFFSETS {
        let ang = away_angle + off;
        let pt = Point {
            x: base.x + ang.cos() * kite_step_px,
            y: base.y + ang.sin() * kite_step_px,
        };
        let r = pt.x.hypot(pt.y);
        if r < min_r + 40.0 || r > max_r {
            continue;
        }
        let score = min_dist_to_known_bases(view, mem, pt) - off.abs() * 120.0;
        if score > best_score {
            best_score = score;
            best = pt;
        }
    }
    best
}

fn is_clear_of_known_bases(
    view: &BotView<'_>,
    mem: &BotMemory,
    pt: Point,
    my_zr: f32,
    balance: &BalanceConfig,
) -> bool {
    let clearance = balance.world.teleport_zone_clearance;
    for vb in &view.visible_bases {
        if (pt.x - vb.pos.x).hypot(pt.y - vb.pos.y) < my_zr + vb.zone_radius + clearance {
            return false;
        }
    }
    for seen in mem.seen_bases.values() {
        let seen_zr = movement::zone_radius(seen.hq_level, balance);
        if (pt.x - seen.pos.x).hypot(pt.y - seen.pos.y) < my_zr + seen_zr + clearance {
            return false;
        }
    }
    true
}

fn min_dist_to_known_bases(view: &BotView<'_>, mem: &BotMemory, pt: Point) -> f32 {
    let mut min_d = f32::INFINITY;
    for vb in &view.visible_bases {
        min_d = min_d.min((pt.x - vb.pos.x).hypot(pt.y - vb.pos.y));
    }
    for seen in mem.seen_bases.values() {
        min_d = min_d.min((pt.x - seen.pos.x).hypot(pt.y - seen.pos.y));
    }
    min_d
}

fn issue_move_if_far(base: &PlayerBase, pt: Point, antispam_dist: f32) -> Option<GameCommand> {
    if let BaseMotion::MoveTo { x: mx, y: my } = base.motion
        && (mx - pt.x).hypot(my - pt.y) < antispam_dist
    {
        return None;
    }
    Some(GameCommand::BaseMove { x: pt.x, y: pt.y })
}

fn my_turret_power(base: &PlayerBase, balance: &BalanceConfig) -> f32 {
    base.grid
        .buildings()
        .values()
        .filter(|b| b.turret_mode().is_some())
        .map(|b| perception::turret_power_of_level(b.level, balance))
        .sum()
}

fn hq_hp_ratio(base: &PlayerBase) -> f32 {
    for b in base.grid.buildings().values() {
        if b.kind == BuildingKind::Hq && b.max_hp > 0.0 {
            return b.hp / b.max_hp;
        }
    }
    1.0
}
