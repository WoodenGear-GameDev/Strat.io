//! Мобильность базы PvP-бота: `BaseMove` (кайт/отход, подлёт к Аттрактору, сближение),
//! `ClearFocus` при отходе/остановке и `BaseTeleport` (побег с приоритетом Движков, атакующий
//! прыжок с динамическим запасом энергии и позиционный прыжок `border_bully`).
//! Все кандидаты телепорта валидируются единой `movement::can_teleport_to` по известным дискам.

use std::f32::consts::TAU;

use crate::arena;
use crate::command::GameCommand;
use crate::config::{BalanceConfig, BotArchetypeConfig};
use crate::grid::AxialCoord;
use crate::movement::{self, BaseDisk};
use crate::types::{BuildingKind, DroneKind, SlotId};
use crate::world::{self, BaseMotion, PlayerBase};

use super::memory::{self, BotMemory, EnergyBudget};
use super::perception::{self, BotView, Point, VisibleBase};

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
    budget: &EnergyBudget,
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
    let my_t_power = memory::my_turret_power(base, balance);
    let my_zr = arena::zone_radius(base.grid.hq_level(), balance);
    let known_disks = collect_known_enemy_disks(view, mem, balance);

    // 1. Защитный побег: критическое Ядро, резкий разбор довоенной прочности базы или превосходящий враг
    // (база с турелями или армия дронов под огнём), с приоритетом Движков при умеренных потерях.
    let hp_range = tac.escape_hq_hp_range;
    let panic_threshold = hp_range[0] + (hp_range[1] - hp_range[0]) * arch.character.preservation;
    let scan_r = my_zr + tac.escape_stronger_scan_extra_px;
    let stronger_close = view.visible_bases.iter().any(|vb| {
        !vb.is_hive
            && !vb.has_shield
            && (vb.pos.x - base.x).hypot(vb.pos.y - base.y) <= scan_r
            && vb.visible_turret_power > my_t_power * tac.attack_tp_power_mult_range[1]
    });
    let under_fire = base.combat.last_attacked_sec < tac.attack_tp_calm_sec;
    let enemy_drone_power: f32 = view
        .enemy_drones
        .iter()
        .filter(|d| (d.pos.x - base.x).hypot(d.pos.y - base.y) <= scan_r)
        .map(|d| perception::drone_power(d.kind, balance))
        .sum();
    let my_home_drone_power: f32 = view
        .my_drones
        .iter()
        .filter(|d| (d.pos.x - base.x).hypot(d.pos.y - base.y) <= scan_r)
        .map(|d| perception::drone_power(d.kind, balance))
        .sum();
    let my_home_defense = (my_t_power + my_home_drone_power).max(1.0);
    let overwhelmed_by_drones = under_fire
        && enemy_drone_power > my_home_defense * tac.attack_tp_power_mult_range[1];
    let effective_hp = hq_ratio.min(mem.combat_retained_ratio);
    let sharp_breakdown = under_fire
        && (mem.combat_retained_ratio <= 1.0 - tac.escape_damage_taken_ratio
            || mem.hp_loss_per_sec >= tac.escape_burst_loss_per_sec);
    let stronger_threat = stronger_close || overwhelmed_by_drones;
    let need_escape = (hq_ratio < panic_threshold
        || sharp_breakdown
        || (stronger_threat && effective_hp < tac.escape_stronger_hp))
        && !(speed >= tac.escape_engine_min_speed
            && effective_hp > tac.escape_engine_safe_hp
            && mem.hp_loss_per_sec < tac.escape_burst_loss_per_sec);

    if need_escape {
        return pick_escape_point(view, mem, &known_disks, rng_seed, balance)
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
        let post_reserve = dynamic_attack_tp_reserve(budget, balance);
        for vb in &view.visible_bases {
            if vb.is_hive || vb.has_shield {
                continue;
            }
            if my_turrets <= vb.visible_turret_count
                || my_t_power < vb.visible_turret_power * power_mult
            {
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
                x: vb.pos.x
                    + angle.cos() * stand_off
                    + (world::next_unit_f32(rng_seed) - 0.5) * jitter,
                y: vb.pos.y
                    + angle.sin() * stand_off
                    + (world::next_unit_f32(rng_seed) - 0.5) * jitter,
            };
            if let Some(cmd) = try_teleport_cmd(view, pt, post_reserve, &known_disks, balance) {
                return Some(cmd);
            }
        }
    }

    // 3. `border_bully`: прыжок к внутренней границе своего кольца на `Lv2+`.
    let min_r = arena::min_ring_border(base.grid.hq_level(), balance);
    if arch.role.prefer_border_camp
        && min_r > 0.0
        && mem.combat_ready
        && base.x.hypot(base.y) > min_r + 650.0
    {
        let angle = base.y.atan2(base.x);
        let target_r = min_r + my_zr + 60.0;
        let pt = Point {
            x: target_r * angle.cos(),
            y: target_r * angle.sin(),
        };
        let post_reserve = dynamic_attack_tp_reserve(budget, balance);
        return try_teleport_cmd(view, pt, post_reserve, &known_disks, balance);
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
    let my_t_power = memory::my_turret_power(base, balance);
    let my_zr = arena::zone_radius(base.grid.hq_level(), balance);
    let min_r = arena::min_ring_border(base.grid.hq_level(), balance);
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

/// Динамический остаток энергии после атакующего ТП: `attack_tp_post_turret_sec` огня турелей
/// плюс `50%` оценочной цены защитного побега на `Lv2+`.
fn dynamic_attack_tp_reserve(budget: &EnergyBudget, balance: &BalanceConfig) -> f32 {
    budget.turret_eps * balance.ai.tactics.attack_tp_post_turret_sec + budget.escape_tp_cost * 0.5
}

/// Выбирает безопасную точку побега через единую `movement::can_teleport_to`
/// (корректно проверяет `min_ring_border + my_zr` и диски всех собственных Узлов на Lv2/Lv3!).
fn pick_escape_point(
    view: &BotView<'_>,
    mem: &BotMemory,
    known_disks: &[BaseDisk],
    rng_seed: &mut u64,
    balance: &BalanceConfig,
) -> Option<Point> {
    let base = view.me;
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
            x: cand.x + (world::next_unit_f32(rng_seed) - 0.5) * jitter,
            y: cand.y + (world::next_unit_f32(rng_seed) - 0.5) * jitter,
        };
        if try_teleport_cmd(view, pt, 0.0, known_disks, balance).is_none() {
            continue;
        }
        let min_enemy_dist = min_dist_to_known_threats(view, mem, pt);
        if best
            .as_ref()
            .is_none_or(|prev| min_enemy_dist > prev.min_enemy_dist)
        {
            best = Some(EscapeCandidate {
                pos: pt,
                min_enemy_dist,
            });
        }
    }
    best.map(|c| c.pos)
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
            is_node: false,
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
            is_node: false,
        });
    }
    disks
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
    let my_zr = arena::zone_radius(base.grid.hq_level(), balance);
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
        let score = min_dist_to_known_bases(mem, pt) - off.abs() * 120.0;
        if score > best_score {
            best_score = score;
            best = pt;
        }
    }
    best
}

/// Минимальная дистанция от точки `pt` до ближайшей известной базы или видимого вражеского дрона.
fn min_dist_to_known_threats(view: &BotView<'_>, mem: &BotMemory, pt: Point) -> f32 {
    let mut min_dist = min_dist_to_known_bases(mem, pt);
    for d in &view.enemy_drones {
        min_dist = min_dist.min((pt.x - d.pos.x).hypot(pt.y - d.pos.y));
    }
    min_dist
}

fn min_dist_to_known_bases(mem: &BotMemory, pt: Point) -> f32 {
    mem.seen_bases
        .values()
        .map(|seen| (pt.x - seen.pos.x).hypot(pt.y - seen.pos.y))
        .fold(f32::INFINITY, f32::min)
}

fn issue_move_if_far(base: &PlayerBase, pt: Point, antispam_dist: f32) -> Option<GameCommand> {
    if let BaseMotion::MoveTo { x: mx, y: my } = base.motion
        && (mx - pt.x).hypot(my - pt.y) < antispam_dist
    {
        return None;
    }
    Some(GameCommand::BaseMove { x: pt.x, y: pt.y })
}

fn hq_hp_ratio(base: &PlayerBase) -> f32 {
    base.grid
        .buildings()
        .get(&SlotId::Full(AxialCoord { q: 0, r: 0 }))
        .filter(|b| b.max_hp > 0.0)
        .map_or(1.0, |b| b.hp / b.max_hp)
}
