//! Планировщик позиции базы PvP-бота: решает КУДА и ЗАЧЕМ базе нужно переместиться
//! (`Escape`, `Beacon`, `AttackBase`, `CampBorder`) и записывает цель `BaseMoveGoal` в `BotMemory`.
//! Самим способом перемещения (ТП vs Движки и объездом препятствий) занимается чистый навигатор `mobility.rs`.

use crate::arena;
use crate::config::{BalanceConfig, BotArchetypeConfig};
use crate::movement;
use crate::world::PlayerBase;
use stratio_types::{AxialCoord, BuildingKind, DroneKind, SlotId};

use super::memory::{BaseGoalKind, BaseMoveGoal, BotMemory};
use super::perception::{BotView, Point, VisibleBase};
use super::power;

/// Дистанция, на которую бот намечает «область отхода» при побеге.
const ESCAPE_GOAL_DIST_PX: f32 = 900.0;
/// Сколько секунд удерживать выбранную область отхода, чтобы не дёргаться между углами.
const ESCAPE_HOLD_SEC: f32 = 3.0;
/// Максимальный возраст записи в `seen_bases`, при котором враг у Аттрактора считается актуальным.
const BEACON_RIVAL_MEMORY_SEC: f32 = 15.0;
/// Веер углов (в радианах) для поиска безопасной области отхода прочь от угрозы.
const ESCAPE_ANGLE_OFFSETS: [f32; 7] = [0.0, 0.45, -0.45, 0.90, -0.90, 1.35, -1.35];

/// Оценка угрозы для базы: есть ли повод для экстренного побега или кайта на Движках.
struct ThreatAssessment {
    threat_pos: Point,
    urgent_escape: bool,
    prefer_engines: bool,
}

/// Обновляет текущую цель движения базы `mem.move_goal` по свежему `BotView`.
pub fn update_goal(
    view: &BotView<'_>,
    mem: &mut BotMemory,
    arch: &BotArchetypeConfig,
    balance: &BalanceConfig,
) {
    let base = view.me;
    let speed = movement::base_move_speed(&base.grid, balance);
    let my_turrets = base.grid.count_kind(BuildingKind::Turret);
    let my_defense = power::my_base_defense(view, balance);
    let my_zr = arena::zone_radius(base.grid.hq_level(), balance);
    let min_r = arena::min_ring_border(base.grid.hq_level(), balance);

    // Если уже добрались до текущей цели — сбрасываем её.
    if let Some(goal) = mem.move_goal
        && (goal.target.x - base.x).hypot(goal.target.y - base.y) <= goal.stop_dist
    {
        mem.move_goal = None;
    }

    // 1. Приоритет №1: побег / кайт от угрозы.
    if let Some(threat) = evaluate_threat(view, mem, my_defense, my_zr, speed, arch, balance) {
        if let Some(goal) = &mut mem.move_goal
            && goal.kind == BaseGoalKind::Escape
            && goal.hold_sec > 0.0
        {
            // Удерживаем выбранную область отхода, но мгновенно обновляем срочность, если просели по HP.
            goal.spend_all_energy = threat.urgent_escape;
            goal.prefer_engines = threat.prefer_engines;
            return;
        }
        let safe_min_r = if min_r > 0.0 {
            min_r + safe_ring_margin(base, my_zr, balance)
        } else {
            0.0
        };
        let max_r = balance.world.map_radius - my_zr - 40.0;
        let away_angle = (base.y - threat.threat_pos.y).atan2(base.x - threat.threat_pos.x);
        let target = pick_escape_area(base, mem, away_angle, safe_min_r, max_r);
        mem.move_goal = Some(BaseMoveGoal {
            kind: BaseGoalKind::Escape,
            target,
            stop_dist: 140.0,
            spend_all_energy: threat.urgent_escape,
            prefer_engines: threat.prefer_engines,
            hold_sec: ESCAPE_HOLD_SEC,
        });
        return;
    }

    // Если раньше убегали, но угроза исчезла — добегаем только пока тикает окно удержания.
    if let Some(goal) = mem.move_goal
        && goal.kind == BaseGoalKind::Escape
    {
        if goal.hold_sec > 0.0 {
            return;
        }
        mem.move_goal = None;
    }

    // 2. Неэкстренное позиционирование: Аттрактор -> слабая база -> граница кольца (`border_bully`).
    if my_turrets >= 2 && mem.combat_ready {
        if let Some(goal) = pick_beacon_goal(view, mem, my_defense, my_zr, balance) {
            mem.move_goal = Some(goal);
            return;
        }
        if let Some(goal) =
            pick_attack_base_goal(view, mem, my_defense, my_zr, speed, arch, balance)
        {
            mem.move_goal = Some(goal);
            return;
        }
    }

    if arch.role.prefer_border_camp
        && min_r > 0.0
        && mem.combat_ready
        && base.x.hypot(base.y) > min_r + 650.0
    {
        let angle = base.y.atan2(base.x);
        let target_r = min_r + safe_ring_margin(base, my_zr, balance) + 40.0;
        mem.move_goal = Some(BaseMoveGoal {
            kind: BaseGoalKind::CampBorder,
            target: Point {
                x: target_r * angle.cos(),
                y: target_r * angle.sin(),
            },
            stop_dist: 120.0,
            spend_all_energy: false,
            prefer_engines: false,
            hold_sec: 0.0,
        });
        return;
    }

    // Ни одна цель не актуальна (враг ушёл/взял щит, маяк исчез) — сбрасываем.
    mem.move_goal = None;
}

/// Безопасный отступ центра базы от внутренней границы кольца: учитывает радиус зоны,
/// док гарнизона вокруг окружности Вельцля и запас на орбитальный разброс дронов.
pub(super) fn safe_ring_margin(base: &PlayerBase, my_zr: f32, balance: &BalanceConfig) -> f32 {
    let dock_r = arena::dock_radius(base.grid.welzl().radius, balance);
    my_zr.max(dock_r) + 90.0
}

/// Единая оценка угрозы для базы (объединяет панику Ядра, резкий разбор, превосходящих врагов и кайт).
fn evaluate_threat(
    view: &BotView<'_>,
    mem: &BotMemory,
    my_defense: f32,
    my_zr: f32,
    speed: f32,
    arch: &BotArchetypeConfig,
    balance: &BalanceConfig,
) -> Option<ThreatAssessment> {
    let base = view.me;
    let tac = &balance.ai.tactics;
    let hq_ratio = hq_hp_ratio(base);
    let hp_range = tac.escape_hq_hp_range;
    let panic_threshold = hp_range[0] + (hp_range[1] - hp_range[0]) * arch.character.preservation;
    let scan_r = my_zr + tac.escape_stronger_scan_extra_px;
    let under_fire = base.combat.last_attacked_sec < tac.attack_tp_calm_sec;

    let stronger_base = view.visible_bases.iter().find(|vb| {
        !vb.has_shield
            && (vb.pos.x - base.x).hypot(vb.pos.y - base.y) <= scan_r
            && vb.visible_defense_power > my_defense * tac.attack_tp_power_mult_range[1]
    });

    let my_pos = Point {
        x: base.x,
        y: base.y,
    };
    let enemy_drone_power = power::drones_power_near(&view.enemy_drones, my_pos, scan_r, balance);
    let nearest_drone_pos = view
        .enemy_drones
        .iter()
        .filter(|d| (d.pos.x - base.x).hypot(d.pos.y - base.y) <= scan_r)
        .min_by(|a, b| {
            let da = (a.pos.x - base.x).hypot(a.pos.y - base.y);
            let db = (b.pos.x - base.x).hypot(b.pos.y - base.y);
            da.total_cmp(&db)
        })
        .map(|d| d.pos);

    let overwhelmed_by_drones =
        under_fire && enemy_drone_power > my_defense.max(1.0) * tac.attack_tp_power_mult_range[1];

    let effective_hp = hq_ratio.min(mem.combat_retained_ratio);
    let sharp_breakdown = under_fire
        && (mem.combat_retained_ratio <= 1.0 - tac.escape_damage_taken_ratio
            || mem.hp_loss_per_sec >= tac.escape_burst_loss_per_sec);
    let stronger_threat = stronger_base.is_some() || overwhelmed_by_drones;

    let urgent_escape = hq_ratio < panic_threshold
        || sharp_breakdown
        || (stronger_threat && effective_hp < tac.escape_stronger_hp);

    if urgent_escape {
        let threat_pos = stronger_base
            .map(|vb| vb.pos)
            .or(nearest_drone_pos)
            .unwrap_or(Point { x: 0.0, y: 0.0 });
        let prefer_engines = speed >= tac.escape_engine_min_speed
            && effective_hp > tac.escape_engine_safe_hp
            && mem.hp_loss_per_sec < tac.escape_burst_loss_per_sec;
        return Some(ThreatAssessment {
            threat_pos,
            urgent_escape: true,
            prefer_engines,
        });
    }

    // Умеренная угроза: не паникуем (ТП не жжём), но кайтим на Движках, если они быстрые.
    if speed >= tac.kite_min_speed
        && let Some(threat_pos) = find_kite_threat(view, my_defense, my_zr, speed, arch, balance)
    {
        return Some(ThreatAssessment {
            threat_pos,
            urgent_escape: false,
            prefer_engines: true,
        });
    }
    None
}

/// Поиск локальной угрозы для кайта на Движках (сильная база или опасные дроны рядом).
fn find_kite_threat(
    view: &BotView<'_>,
    my_defense: f32,
    my_zr: f32,
    speed: f32,
    arch: &BotArchetypeConfig,
    balance: &BalanceConfig,
) -> Option<Point> {
    let base = view.me;
    let tac = &balance.ai.tactics;
    for vb in &view.visible_bases {
        if !vb.has_shield
            && (vb.pos.x - base.x).hypot(vb.pos.y - base.y)
                <= my_zr + tac.kite_threat_base_extra_px
            && vb.visible_defense_power > my_defense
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

/// Выбирает «область отхода» в `~900 px` прочь от угрозы внутри безопасной зоны кольца.
fn pick_escape_area(
    base: &PlayerBase,
    mem: &BotMemory,
    away_angle: f32,
    safe_min_r: f32,
    max_r: f32,
) -> Point {
    let mut best = Point { x: base.x, y: base.y };
    let mut best_score = f32::NEG_INFINITY;
    for off in ESCAPE_ANGLE_OFFSETS {
        let ang = away_angle + off;
        let pt = Point {
            x: base.x + ang.cos() * ESCAPE_GOAL_DIST_PX,
            y: base.y + ang.sin() * ESCAPE_GOAL_DIST_PX,
        };
        let r = pt.x.hypot(pt.y);
        if r < safe_min_r || r > max_r {
            continue;
        }
        let min_base_dist = mem
            .seen_bases
            .values()
            .map(|seen| (pt.x - seen.pos.x).hypot(pt.y - seen.pos.y))
            .fold(f32::INFINITY, f32::min);
        let score = min_base_dist - off.abs() * 180.0;
        if score > best_score {
            best_score = score;
            best = pt;
        }
    }
    best
}

/// Подбирает ближайший подходящий Аттрактор (сохраняя текущий `Beacon(id)`, если он ещё актуален).
fn pick_beacon_goal(
    view: &BotView<'_>,
    mem: &BotMemory,
    my_defense: f32,
    my_zr: f32,
    balance: &BalanceConfig,
) -> Option<BaseMoveGoal> {
    let base = view.me;
    let tac = &balance.ai.tactics;
    let cur_beacon_id = match mem.move_goal.map(|g| g.kind) {
        Some(BaseGoalKind::Beacon(id)) => Some(id),
        _ => None,
    };

    let mut best_attr = None;
    let mut best_dist = f32::INFINITY;
    for attr in &view.attractors {
        if attr.telegraph_remaining_sec > tac.beacon_telegraph_lead_sec {
            continue;
        }
        let dist = (attr.pos.x - base.x).hypot(attr.pos.y - base.y);
        if dist > tac.attractor_move_max_dist {
            continue;
        }
        let rival_visible = view.visible_bases.iter().any(|vb| {
            !vb.has_shield
                && (vb.pos.x - attr.pos.x).hypot(vb.pos.y - attr.pos.y) <= 440.0
                && vb.visible_defense_power >= my_defense
        });
        let rival_remembered = mem.seen_bases.values().any(|seen| {
            !seen.has_shield
                && seen.age_sec <= BEACON_RIVAL_MEMORY_SEC
                && (seen.pos.x - attr.pos.x).hypot(seen.pos.y - attr.pos.y) <= 440.0
                && seen.defense_power >= my_defense
        });
        if rival_visible || rival_remembered {
            continue;
        }
        if cur_beacon_id == Some(attr.id) {
            best_attr = Some((attr, dist));
            break;
        }
        if dist < best_dist {
            best_dist = dist;
            best_attr = Some((attr, dist));
        }
    }

    let (attr, dist) = best_attr?;
    let desired_dist = my_zr + tac.attractor_stop_extra_px;
    if dist <= desired_dist + 35.0 {
        return None;
    }
    let angle = (base.y - attr.pos.y).atan2(base.x - attr.pos.x);
    Some(BaseMoveGoal {
        kind: BaseGoalKind::Beacon(attr.id),
        target: Point {
            x: attr.pos.x + angle.cos() * desired_dist,
            y: attr.pos.y + angle.sin() * desired_dist,
        },
        stop_dist: 45.0,
        spend_all_energy: false,
        prefer_engines: false,
        hold_sec: 0.0,
    })
}

/// Подбирает ближайшую более слабую видимую базу без щита, сверяясь с памятью `mem.seen_bases`,
/// чтобы бот не забывал реальную оборону врага (турели + дронов), когда часть базы ушла в туман.
fn pick_attack_base_goal(
    view: &BotView<'_>,
    mem: &BotMemory,
    my_defense: f32,
    my_zr: f32,
    speed: f32,
    arch: &BotArchetypeConfig,
    balance: &BalanceConfig,
) -> Option<BaseMoveGoal> {
    let base = view.me;
    let tac = &balance.ai.tactics;
    let power_mult = if arch.role.turret_share >= 0.80 {
        tac.attack_tp_power_mult_range[0]
    } else {
        tac.attack_move_power_mult
    };

    let mut best_enemy: Option<&VisibleBase> = None;
    let mut best_dist = f32::INFINITY;
    for vb in &view.visible_bases {
        if vb.has_shield {
            continue;
        }
        let known_defense = mem
            .seen_bases
            .get(&vb.id)
            .map_or(vb.visible_defense_power, |s| {
                s.defense_power.max(vb.visible_defense_power)
            });
        if my_defense < known_defense * power_mult {
            continue;
        }
        let dist = (vb.pos.x - base.x).hypot(vb.pos.y - base.y);
        // При наличии движков сближаемся в пределах `enemy_move_max_dist`, для ТП-дропа — по всему обзору.
        if speed >= tac.attack_move_min_speed && dist > tac.enemy_move_max_dist {
            continue;
        }
        if dist < best_dist {
            best_dist = dist;
            best_enemy = Some(vb);
        }
    }

    let enemy = best_enemy?;
    let stand_off = my_zr + enemy.zone_radius + tac.enemy_stop_extra_px;
    if best_dist <= stand_off + 25.0 {
        return None;
    }
    let angle = (base.y - enemy.pos.y).atan2(base.x - enemy.pos.x);
    Some(BaseMoveGoal {
        kind: BaseGoalKind::AttackBase(enemy.id),
        target: Point {
            x: enemy.pos.x + angle.cos() * stand_off,
            y: enemy.pos.y + angle.sin() * stand_off,
        },
        stop_dist: 35.0,
        spend_all_energy: false,
        prefer_engines: false,
        hold_sec: 0.0,
    })
}

fn hq_hp_ratio(base: &PlayerBase) -> f32 {
    base.grid
        .buildings()
        .get(&SlotId::Full(AxialCoord { q: 0, r: 0 }))
        .filter(|b| b.max_hp > 0.0)
        .map_or(1.0, |b| b.hp / b.max_hp)
}
