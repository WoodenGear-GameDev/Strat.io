//! Мобильность базы и режимы Турелей PvP-бота: `SetTurretMode` (`2.0` с), `BaseMove` (отход/кайт,
//! подлёт к Аттрактору, сближение с более слабой базой) и `BaseTeleport` (`8.0` с, побег/атака/`border_bully`).

use std::f32::consts::TAU;

use crate::building::{BuildingKind, SlotId, TurretMode};
use crate::config::{BalanceConfig, BotArchetypeConfig};
use crate::drone::DroneKind;
use crate::economy;
use crate::grid;
use crate::movement::{self, BaseMotion, VisionArea};
use crate::world::{GameCommand, PlayerBase, WorldState};

use super::{BotMemory, tactics};

/// Выбирает приоритетное действие мобильности или переключения режима Турели внутри фокуса `Base`.
/// Исполняется до обычной стройки, чтобы побег и переключение Турелей не задерживались.
pub fn pick_action(
    world: &WorldState,
    base: &PlayerBase,
    vision: &[VisionArea],
    mem: &mut BotMemory,
    arch: &BotArchetypeConfig,
    rng_seed: &mut u64,
    balance: &BalanceConfig,
) -> Option<GameCommand> {
    // 1. Защитный или атакующий Гиперпрыжок (`teleport_cooldown_sec = 8.0` с).
    if !matches!(base.motion, BaseMotion::Teleporting { .. }) && mem.teleport_cooldown_sec <= 0.0 {
        if let Some(cmd) = pick_teleport_action(world, base, vision, mem, arch, rng_seed, balance) {
            mem.teleport_cooldown_sec = balance.ai.pacing.teleport_cooldown_sec;
            return Some(cmd);
        }
    }

    // 2. Переключение режимов Турелей (`Auto` / `Plasma` / `Siege`, `turret_mode_cooldown_sec = 2.0` с).
    if mem.turret_mode_cooldown_sec <= 0.0 {
        if let Some(cmd) = pick_turret_mode_action(world, base, vision, arch, balance) {
            mem.turret_mode_cooldown_sec = balance.ai.pacing.turret_mode_cooldown_sec;
            return Some(cmd);
        }
    }

    // 3. Движение базы на Движках (`BaseMove`: отход/кайт, подлёт к Аттрактору, сближение).
    pick_base_move_action(world, base, vision, mem, arch, balance)
}

/// Переключает до `1` Турели `Lv2+` (внешние первыми, без перекидывания `Siege <-> Plasma`, пока есть `Auto`).
fn pick_turret_mode_action(
    world: &WorldState,
    base: &PlayerBase,
    vision: &[VisionArea],
    arch: &BotArchetypeConfig,
    balance: &BalanceConfig,
) -> Option<GameCommand> {
    let in_combat = base.combat.last_attacked_sec < 4.0;
    let cap = economy::energy_cap(&base.grid, balance).max(1.0);
    let low_energy = in_combat && base.economy.energy < cap * 0.15;

    // Собираем Турели `Lv2+` от внешних к внутренним (в бою повреждённые не трогаем).
    let mut turrets: Vec<(SlotId, u8, u8, f32)> = base
        .grid
        .buildings()
        .iter()
        .filter_map(|(&slot, b)| {
            let mode = b.turret_mode()?;
            if b.level < 2 || (in_combat && b.hp < b.max_hp * 0.90) {
                return None;
            }
            let (lx, ly) = grid::axial_to_pixel(slot.coord(), balance.world.hex_size);
            Some((slot, b.level, mode.to_u8(), lx.hypot(ly)))
        })
        .collect();
    if turrets.is_empty() {
        return None;
    }
    turrets.sort_by(|a, b| b.3.total_cmp(&a.3));

    // Энергосбережение: при критически низкой энергии возвращаем дорогие режимы в `Auto` (`0`).
    if low_energy {
        if let Some(&(slot, _, _, _)) = turrets.iter().find(|t| t.2 != 0) {
            return Some(GameCommand::SetTurretMode {
                slot,
                mode: TurretMode::Autocannon,
            });
        }
        return None;
    }

    // Оцениваем видимых врагов в радиусе огня вокруг базы.
    let scan_r = movement::zone_radius(base.grid.hq_level(), balance) + 420.0;
    let mut enemy_swarm = 0usize;
    let mut enemy_titans = 0usize;
    for d in &world.drones.items {
        if d.owner_id != base.id
            && (d.x - base.x).hypot(d.y - base.y) <= scan_r
            && tactics::is_point_visible(d.x, d.y, vision)
        {
            enemy_swarm += 1;
            if d.kind == DroneKind::Titan {
                enemy_titans += 1;
            }
        }
    }
    let enemy_base_near = world.bases.values().any(|other| {
        other.id != base.id
            && !other.combat.has_shield()
            && (other.x - base.x).hypot(other.y - base.y) <= scan_r + 120.0
            && tactics::is_point_visible(other.x, other.y, vision)
    });

    let total = turrets.len();
    let lv3_count = turrets.iter().filter(|t| t.1 >= 3).count();
    let cur_plasma = turrets.iter().filter(|t| t.2 == 1).count();
    let cur_siege = turrets.iter().filter(|t| t.2 == 2).count();
    let has_auto = turrets.iter().any(|t| t.2 == 0);

    let desired_siege = if lv3_count == 0 {
        0
    } else if arch.role.turret_share >= 0.70 || enemy_base_near || enemy_titans > 0 {
        ((lv3_count as f32) * 0.65).ceil() as usize
    } else {
        (lv3_count / 3).max(if enemy_titans > 0 { 1 } else { 0 })
    };
    let desired_plasma = if enemy_swarm >= 6 {
        ((total.saturating_sub(desired_siege)) as f32 * 0.60).ceil() as usize
    } else if enemy_swarm >= 3 {
        1.min(total.saturating_sub(desired_siege))
    } else {
        0
    };

    // 1. Нужно больше `Siege` (`2`): берём внешнюю Lv3-турель (в `Auto`, если есть свободные `Auto`).
    if cur_siege < desired_siege {
        if let Some(&(slot, _, _, _)) = turrets
            .iter()
            .find(|t| t.1 >= 3 && t.2 != 2 && (!has_auto || t.2 == 0))
        {
            return Some(GameCommand::SetTurretMode {
                slot,
                mode: TurretMode::Siege,
            });
        }
    }
    // 2. Нужно больше `Plasma` (`1`): берём `Auto` (не перекидываем `Siege`, пока есть `Auto`).
    if cur_plasma < desired_plasma {
        if let Some(&(slot, _, _, _)) = turrets
            .iter()
            .find(|t| t.2 != 1 && (!has_auto || t.2 == 0))
        {
            return Some(GameCommand::SetTurretMode {
                slot,
                mode: TurretMode::Plasma,
            });
        }
    }
    // 3. Лишние `Plasma` без роя возвращаем в экономичный `Auto`.
    if cur_plasma > desired_plasma && enemy_swarm == 0 {
        if let Some(&(slot, _, _, _)) = turrets.iter().find(|t| t.2 == 1) {
            return Some(GameCommand::SetTurretMode {
                slot,
                mode: TurretMode::Autocannon,
            });
        }
    }
    None
}

/// Движение базы на Движках (`BaseMove`): (1) отход/кайт, (2) подлёт к Аттрактору, (3) сближение с врагом.
fn pick_base_move_action(
    world: &WorldState,
    base: &PlayerBase,
    vision: &[VisionArea],
    mem: &BotMemory,
    arch: &BotArchetypeConfig,
    balance: &BalanceConfig,
) -> Option<GameCommand> {
    let speed = movement::base_move_speed(&base.grid, balance);
    if speed < 45.0 {
        return None;
    }

    let my_turrets = base.grid.count_kind(BuildingKind::Turret);
    let my_t_power = turret_power(base);
    let my_zr = movement::zone_radius(base.grid.hq_level(), balance);
    let min_r = movement::min_ring_border(base.grid.hq_level(), balance);
    let max_r = balance.world.map_radius - my_zr - 40.0;

    // 1. Отход и кайт (`speed >= 55`).
    if speed >= 55.0 {
        let threat_center = find_base_threat_center(world, base, vision, my_t_power, speed, arch, balance);
        if let Some((tx, ty)) = threat_center {
            let away_angle = (base.y - ty).atan2(base.x - tx);
            let best_pt = pick_best_kite_point(world, base, away_angle, min_r, max_r);
            return issue_move_if_far(base, best_pt.0, best_pt.1);
        }
        if !mem.combat_ready {
            return None;
        }
    }

    if my_turrets < 2 || !mem.combat_ready {
        return None;
    }

    // 2. Подлёт к Аттрактору (включая телеграф `<= 15` с), если рядом нет более сильной вражеской базы.
    for attr in &world.attractors.items {
        if attr.telegraph_remaining_sec > balance.ai.tactics.beacon_telegraph_lead_sec {
            continue;
        }
        let dist = (attr.x - base.x).hypot(attr.y - base.y);
        if dist > 1500.0 {
            continue;
        }
        let rival_near = world.bases.values().any(|other| {
            other.id != base.id
                && !other.is_hive()
                && (other.x - attr.x).hypot(other.y - attr.y) <= 440.0
                && tactics::is_point_visible(other.x, other.y, vision)
                && turret_power(other) >= my_t_power
        });
        if rival_near {
            continue;
        }
        let desired_dist = my_zr + 175.0;
        if dist > desired_dist + 45.0 {
            let angle = (base.y - attr.y).atan2(base.x - attr.x);
            let gx = attr.x + angle.cos() * desired_dist;
            let gy = attr.y + angle.sin() * desired_dist;
            return issue_move_if_far(base, gx, gy);
        }
    }

    // 3. Сближение с видимой базой врага без щита (не Улей), если своих турелей строго больше.
    let mut best_target: Option<(&PlayerBase, f32)> = None;
    for other in world.bases.values() {
        if other.id == base.id || other.is_hive() || other.combat.has_shield() {
            continue;
        }
        if !tactics::is_point_visible(other.x, other.y, vision) {
            continue;
        }
        let other_turrets = other.grid.count_kind(BuildingKind::Turret);
        if my_turrets <= other_turrets || my_t_power <= turret_power(other) * 1.10 {
            continue;
        }
        let dist = (other.x - base.x).hypot(other.y - base.y);
        if dist <= 1300.0 && best_target.is_none_or(|(_, prev)| dist < prev) {
            best_target = Some((other, dist));
        }
    }
    if let Some((enemy, dist)) = best_target {
        let stop_dist = my_zr + movement::zone_radius(enemy.grid.hq_level(), balance) + 140.0;
        if dist > stop_dist + 40.0 {
            let angle = (base.y - enemy.y).atan2(base.x - enemy.x);
            let gx = enemy.x + angle.cos() * stop_dist;
            let gy = enemy.y + angle.sin() * stop_dist;
            return issue_move_if_far(base, gx, gy);
        }
    }
    None
}

/// Защитный побег, атакующий турель-дроп и позиционный прыжок `border_bully` (`BaseTeleport`).
fn pick_teleport_action(
    world: &WorldState,
    base: &PlayerBase,
    vision: &[VisionArea],
    mem: &BotMemory,
    arch: &BotArchetypeConfig,
    rng_seed: &mut u64,
    balance: &BalanceConfig,
) -> Option<GameCommand> {
    let speed = movement::base_move_speed(&base.grid, balance);
    let hq_ratio = hq_hp_ratio(base);
    let pres = arch.character.preservation;
    let my_turrets = base.grid.count_kind(BuildingKind::Turret);
    let my_t_power = turret_power(base);
    let my_zr = movement::zone_radius(base.grid.hq_level(), balance);
    let jitter = balance.ai.tactics.teleport_jitter_px;

    // 1. Защитный побег (с приоритетом Движков, если база быстрая `>= 85` и Ядро `> 65%`).
    let panic_hq = hq_ratio < (0.42 + 0.14 * pres);
    let stronger_base_close = world.bases.values().any(|other| {
        other.id != base.id
            && !other.is_hive()
            && !other.combat.has_shield()
            && (other.x - base.x).hypot(other.y - base.y) <= my_zr + 320.0
            && tactics::is_point_visible(other.x, other.y, vision)
            && turret_power(other) > my_t_power * 1.15
    });
    let need_escape = (panic_hq || (stronger_base_close && hq_ratio < 0.76))
        && !(speed >= 85.0 && hq_ratio > 0.65);

    if need_escape {
        if let Some((tx, ty)) = pick_escape_teleport_point(world, base, vision, rng_seed, jitter, balance) {
            return Some(GameCommand::BaseTeleport { x: tx, y: ty });
        }
        return None;
    }

    // 2. Атакующий прыжок (`>= 2` турелей, `combat_ready`, до врага лететь `> 6` с).
    if my_turrets >= 2 && mem.combat_ready && base.combat.last_attacked_sec >= 2.0 {
        let power_mult = if arch.role.turret_share >= 0.80 { 1.05 } else { 1.15 };
        for other in world.bases.values() {
            if other.id == base.id || other.is_hive() || other.combat.has_shield() {
                continue;
            }
            if !tactics::is_point_visible(other.x, other.y, vision) {
                continue;
            }
            let other_turrets = other.grid.count_kind(BuildingKind::Turret);
            if my_turrets <= other_turrets || my_t_power < turret_power(other) * power_mult {
                continue;
            }
            let dist = (other.x - base.x).hypot(other.y - base.y);
            if speed > 1.0 && dist / speed <= 6.0 {
                continue;
            }
            let enemy_zr = movement::zone_radius(other.grid.hq_level(), balance);
            let stand_off = my_zr + enemy_zr + balance.world.teleport_zone_clearance + 14.0;
            let angle = (base.y - other.y).atan2(base.x - other.x);
            let tx = other.x + angle.cos() * stand_off + (next_unit_f32(rng_seed) - 0.5) * jitter;
            let ty = other.y + angle.sin() * stand_off + (next_unit_f32(rng_seed) - 0.5) * jitter;
            let cost = movement::teleport_cost(&base.grid, base.x, base.y, tx, ty, balance);
            if tactics::is_point_visible(tx, ty, vision)
                && base.economy.energy >= cost + 80.0
                && is_clear_of_bases(world, base.id, tx, ty, my_zr, balance)
            {
                return Some(GameCommand::BaseTeleport { x: tx, y: ty });
            }
        }
    }

    // 3. `border_bully`: на `Lv2+` прыжок к внутренней границе своего кольца, если улетел далеко.
    let min_r = movement::min_ring_border(base.grid.hq_level(), balance);
    if arch.role.prefer_border_camp && min_r > 0.0 && mem.combat_ready {
        let cur_r = base.x.hypot(base.y);
        if cur_r > min_r + 650.0 {
            let angle = base.y.atan2(base.x);
            let target_r = min_r + my_zr + 60.0;
            let tx = target_r * angle.cos();
            let ty = target_r * angle.sin();
            let cost = movement::teleport_cost(&base.grid, base.x, base.y, tx, ty, balance);
            if tactics::is_point_visible(tx, ty, vision)
                && base.economy.energy >= cost + 120.0
                && is_clear_of_bases(world, base.id, tx, ty, my_zr, balance)
            {
                return Some(GameCommand::BaseTeleport { x: tx, y: ty });
            }
        }
    }
    None
}

fn pick_escape_teleport_point(
    world: &WorldState,
    base: &PlayerBase,
    vision: &[VisionArea],
    rng_seed: &mut u64,
    jitter: f32,
    balance: &BalanceConfig,
) -> Option<(f32, f32)> {
    let my_zr = movement::zone_radius(base.grid.hq_level(), balance);
    let min_r = movement::min_ring_border(base.grid.hq_level(), balance);
    let max_r = balance.world.map_radius - my_zr - 40.0;

    let mut candidates: Vec<(f32, f32)> = Vec::new();
    // Позиции своих дронов на дистанции `400..900` px.
    for d in &world.drones.items {
        if d.owner_id == base.id {
            let dist = (d.x - base.x).hypot(d.y - base.y);
            if (400.0..=900.0).contains(&dist) {
                candidates.push((d.x, d.y));
            }
        }
    }
    // 8 направлений по краю обзора базы.
    let base_vis = vision.first().map_or(400.0, |v| (v.radius - 40.0).max(200.0));
    for i in 0..8 {
        let ang = (i as f32) * (TAU / 8.0);
        candidates.push((base.x + ang.cos() * base_vis, base.y + ang.sin() * base_vis));
    }

    let mut best: Option<(f32, f32, f32)> = None;
    for (cx, cy) in candidates {
        let tx = cx + (next_unit_f32(rng_seed) - 0.5) * jitter;
        let ty = cy + (next_unit_f32(rng_seed) - 0.5) * jitter;
        let r = tx.hypot(ty);
        if r < min_r + 20.0 || r > max_r {
            continue;
        }
        if !tactics::is_point_visible(tx, ty, vision)
            || !is_clear_of_bases(world, base.id, tx, ty, my_zr, balance)
        {
            continue;
        }
        let cost = movement::teleport_cost(&base.grid, base.x, base.y, tx, ty, balance);
        if base.economy.energy < cost {
            continue;
        }
        let min_enemy_dist = world
            .bases
            .values()
            .filter(|o| o.id != base.id && tactics::is_point_visible(o.x, o.y, vision))
            .map(|o| (tx - o.x).hypot(ty - o.y))
            .fold(f32::INFINITY, f32::min);
        if best.is_none_or(|(_, _, prev)| min_enemy_dist > prev) {
            best = Some((tx, ty, min_enemy_dist));
        }
    }
    best.map(|(x, y, _)| (x, y))
}

fn find_base_threat_center(
    world: &WorldState,
    base: &PlayerBase,
    vision: &[VisionArea],
    my_t_power: f32,
    speed: f32,
    arch: &BotArchetypeConfig,
    balance: &BalanceConfig,
) -> Option<(f32, f32)> {
    let my_zr = movement::zone_radius(base.grid.hq_level(), balance);
    for other in world.bases.values() {
        if other.id == base.id || other.combat.has_shield() {
            continue;
        }
        if (other.x - base.x).hypot(other.y - base.y) <= my_zr + 380.0
            && tactics::is_point_visible(other.x, other.y, vision)
            && turret_power(other) > my_t_power
        {
            return Some((other.x, other.y));
        }
    }
    if speed >= 120.0 || arch.character.preservation >= 0.40 {
        for d in &world.drones.items {
            if d.owner_id != base.id
                && (d.x - base.x).hypot(d.y - base.y) <= my_zr + 280.0
                && tactics::is_point_visible(d.x, d.y, vision)
                && (d.kind == DroneKind::Titan || base.combat.last_attacked_sec < 2.0)
            {
                return Some((d.x, d.y));
            }
        }
    }
    None
}

fn pick_best_kite_point(
    world: &WorldState,
    base: &PlayerBase,
    away_angle: f32,
    min_r: f32,
    max_r: f32,
) -> (f32, f32) {
    let offsets = [0.0_f32, 0.45, -0.45, 0.90, -0.90];
    let mut best = (base.x, base.y);
    let mut best_score = f32::NEG_INFINITY;
    for off in offsets {
        let ang = away_angle + off;
        let x = base.x + ang.cos() * 380.0;
        let y = base.y + ang.sin() * 380.0;
        let r = x.hypot(y);
        if r < min_r + 40.0 || r > max_r {
            continue;
        }
        let min_other = world
            .bases
            .values()
            .filter(|o| o.id != base.id)
            .map(|o| (x - o.x).hypot(y - o.y))
            .fold(f32::INFINITY, f32::min);
        let score = min_other - off.abs() * 120.0;
        if score > best_score {
            best_score = score;
            best = (x, y);
        }
    }
    best
}

fn issue_move_if_far(base: &PlayerBase, x: f32, y: f32) -> Option<GameCommand> {
    if let BaseMotion::MoveTo { x: mx, y: my } = base.motion
        && (mx - x).hypot(my - y) < 80.0
    {
        return None;
    }
    Some(GameCommand::BaseMove { x, y })
}

fn is_clear_of_bases(
    world: &WorldState,
    my_id: u32,
    x: f32,
    y: f32,
    my_zr: f32,
    balance: &BalanceConfig,
) -> bool {
    let clearance = balance.world.teleport_zone_clearance;
    for other in world.bases.values() {
        if other.id == my_id {
            continue;
        }
        let min_dist = my_zr + movement::zone_radius(other.grid.hq_level(), balance) + clearance;
        if (x - other.x).hypot(y - other.y) < min_dist {
            return false;
        }
    }
    true
}

fn turret_power(base: &PlayerBase) -> f32 {
    let mut total = 0.0_f32;
    for b in base.grid.buildings().values() {
        if b.kind == BuildingKind::Turret {
            total += match b.level {
                1 => 4.0,
                2 => 7.5,
                _ => 12.0,
            };
        }
    }
    total
}

fn hq_hp_ratio(base: &PlayerBase) -> f32 {
    for b in base.grid.buildings().values() {
        if b.kind == BuildingKind::Hq && b.max_hp > 0.0 {
            return b.hp / b.max_hp;
        }
    }
    1.0
}

fn next_u64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn next_unit_f32(state: &mut u64) -> f32 {
    ((next_u64(state) >> 40) as f32) / ((1u32 << 24) as f32)
}
