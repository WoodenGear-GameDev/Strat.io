//! Граница честного восприятия PvP-бота (`docs/network_and_meta.md` §3).
//! Это единственный модуль внутри `ai/pvp_bot/`, который принимает `&WorldState`.
//! Он фильтрует арену строго через `movement::collect_player_vision` с запасом `server_fog_pad`
//! (1-в-1 с `stratio-game/src/visibility/fog.rs`) и обновляет личную память `SeenBase`.

use std::collections::BTreeMap;

use crate::building::{BuildingKind, SlotId};
use crate::combat;
use crate::config::BalanceConfig;
use crate::drone::{DroneKind, DroneState};
use crate::movement::{self, VisionArea};
use crate::world::{PlayerBase, WorldState};

/// Именованная точка на арене (вместо кортежей `(f32, f32)`).
#[derive(Clone, Copy)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

/// Один видимый модуль чужой базы (попадает в `VisibleBase` только при попадании в `vision + pad`).
#[derive(Clone, Copy)]
pub struct VisibleModule {
    pub slot: SlotId,
    pub kind: BuildingKind,
    pub hp_ratio: f32,
}

/// Один видимый дрон (свой либо чужой, прошедший фильтр тумана войны).
#[derive(Clone, Copy)]
pub struct VisibleDrone {
    pub kind: DroneKind,
    pub state: DroneState,
    pub pos: Point,
}

/// Глобально видимый Аттрактор (аналог `AttractorSnapshot`).
#[derive(Clone, Copy)]
pub struct VisibleAttractor {
    pub id: u32,
    pub ring: u8,
    pub pos: Point,
    pub hp_ratio: f32,
    pub telegraph_remaining_sec: f32,
    pub is_active: bool,
}

/// Видимая прямо сейчас чужая база (прошедшая фильтр `movement::collect_player_vision + server_fog_pad`).
pub struct VisibleBase {
    pub id: u32,
    pub pos: Point,
    /// `true`, только если сам центр/слот Ядра `(0, 0)` находится в круге обзора.
    pub center_visible: bool,
    /// Уровень Ядра доступен только когда виден слот Ядра (`center_visible == true`),
    /// чтобы краевой обзор не подглядывал уровень скрытого Ядра.
    pub hq_level: Option<u8>,
    pub zone_radius: f32,
    pub is_hive: bool,
    pub has_shield: bool,
    pub visible_modules: Vec<VisibleModule>,
    pub visible_turret_count: usize,
    pub visible_engine_count: usize,
    pub visible_module_count: usize,
    pub visible_turret_power: f32,
    pub visible_defense_power: f32,
    /// Средняя доля HP, посчитанная **строго по видимым модулям** (без скрытых).
    pub visible_hp_ratio: f32,
}

/// Запись о замеченной базе в личной памяти тумана войны бота.
#[derive(Clone, Copy)]
pub struct SeenBase {
    pub pos: Point,
    pub hq_level: u8,
    pub hp_ratio: f32,
    pub turret_count: usize,
    pub defense_power: f32,
    pub has_shield: bool,
    pub is_hive: bool,
    pub age_sec: f32,
}

/// Отфильтрованный срез мира для одного PvP-бота.
/// Все модули принятия решений (`economy_ai`, `builder`, `missions`, `turrets`, `mobility`)
/// работают строго с `&BotView` и не имеют доступа к `&WorldState`.
pub struct BotView<'a> {
    pub me: &'a PlayerBase,
    pub vision: Vec<VisionArea>,
    pub my_drones: Vec<VisibleDrone>,
    pub enemy_drones: Vec<VisibleDrone>,
    pub visible_bases: Vec<VisibleBase>,
    pub attractors: Vec<VisibleAttractor>,
    pub red_fog: Vec<Point>,
    /// Легальное исключение Топ-3: строго координаты `(x, y)` без `player_id`, щита и зданий.
    pub top_leaders: Vec<Point>,
    /// Легальное исключение `intruder_ping`: координаты высокотировых дронов во внутренних кольцах.
    pub intruder_pings: Vec<Point>,
}

/// Строит честный срез `BotView` для бота `me` и обновляет его память `seen_bases`.
pub fn build_view<'a>(
    world: &WorldState,
    me: &'a PlayerBase,
    seen_bases: &mut BTreeMap<u32, SeenBase>,
    dt_sec: f32,
    balance: &BalanceConfig,
) -> BotView<'a> {
    let vision = movement::collect_player_vision(
        me.id,
        me.x,
        me.y,
        &me.grid,
        &world.drones.items,
        balance,
    );
    let pad = balance.world.server_fog_pad;
    let (my_drones, enemy_drones) = collect_visible_drones(world, me.id, &vision, pad);
    let visible_bases = collect_visible_bases(world, me, &vision, pad, balance);
    update_seen_bases(world, &visible_bases, &vision, pad, seen_bases, dt_sec, balance);

    let attractors = world
        .attractors
        .items
        .iter()
        .map(|a| VisibleAttractor {
            id: a.id,
            ring: a.ring,
            pos: Point { x: a.x, y: a.y },
            hp_ratio: if a.max_hp > 0.0 { a.hp / a.max_hp } else { 1.0 },
            telegraph_remaining_sec: a.telegraph_remaining_sec,
            is_active: a.is_active(),
        })
        .collect();
    let red_fog = world
        .combat
        .red_fog
        .iter()
        .map(|spot| Point { x: spot.x, y: spot.y })
        .collect();
    let top_leaders = collect_top_leader_points(world, me.id, balance);
    let intruder_pings = collect_intruder_ping_points(world, me.id, balance);

    BotView {
        me,
        vision,
        my_drones,
        enemy_drones,
        visible_bases,
        attractors,
        red_fog,
        top_leaders,
        intruder_pings,
    }
}

/// Вес боевой мощи одного дрона из `balance/ai.toml` (`[tactics].drone_power`).
pub fn drone_power(kind: DroneKind, balance: &BalanceConfig) -> f32 {
    let p = balance.ai.tactics.drone_power;
    match kind {
        DroneKind::Raider => p[0],
        DroneKind::Shooter => p[1],
        DroneKind::Titan => p[2],
    }
}

/// Вес боевой мощи одной Турели уровня `level` из `balance/ai.toml` (`[tactics].turret_power`).
pub fn turret_power_of_level(level: u8, balance: &BalanceConfig) -> f32 {
    let idx = (level.clamp(1, 3) - 1) as usize;
    balance.ai.tactics.turret_power[idx]
}

/// Проверяет попадание точки `(x, y)` в круги обзора игрока с учётом `server_fog_pad`.
pub fn is_point_visible(x: f32, y: f32, vision: &[VisionArea], pad: f32) -> bool {
    vision
        .iter()
        .any(|area| (x - area.x).hypot(y - area.y) <= area.radius + pad)
}

/// Собирает всех своих дронов и только видимых вражеских дронов (`vision + pad`).
fn collect_visible_drones(
    world: &WorldState,
    my_id: u32,
    vision: &[VisionArea],
    pad: f32,
) -> (Vec<VisibleDrone>, Vec<VisibleDrone>) {
    let mut mine = Vec::new();
    let mut enemies = Vec::new();
    for d in &world.drones.items {
        let entry = VisibleDrone {
            kind: d.kind,
            state: d.state,
            pos: Point { x: d.x, y: d.y },
        };
        if d.owner_id == my_id {
            mine.push(entry);
        } else if is_point_visible(d.x, d.y, vision, pad) {
            enemies.push(entry);
        }
    }
    (mine, enemies)
}

/// Собирает все чужие базы, у которых виден центр либо хотя бы один живой модуль.
fn collect_visible_bases(
    world: &WorldState,
    me: &PlayerBase,
    vision: &[VisionArea],
    pad: f32,
    balance: &BalanceConfig,
) -> Vec<VisibleBase> {
    let hex_size = balance.world.hex_size;
    let mut result = Vec::new();

    for (&other_id, other) in &world.bases {
        if other_id == me.id {
            continue;
        }
        let center_visible = is_point_visible(other.x, other.y, vision, pad);
        let mut visible_modules = Vec::new();
        let mut visible_turret_count = 0usize;
        let mut visible_engine_count = 0usize;
        let mut visible_turret_power = 0.0_f32;
        let mut defense_power = 0.0_f32;
        let mut hp_sum = 0.0_f32;
        let mut max_hp_sum = 0.0_f32;
        let mut vis_x_sum = 0.0_f32;
        let mut vis_y_sum = 0.0_f32;

        for (&slot, b) in other.grid.buildings() {
            let (bx, by) = combat::building_world_pos(other, slot, hex_size);
            if !is_point_visible(bx, by, vision, pad) {
                continue;
            }
            let ratio = if b.max_hp > 0.0 { b.hp / b.max_hp } else { 1.0 };
            hp_sum += b.hp;
            max_hp_sum += b.max_hp;
            vis_x_sum += bx;
            vis_y_sum += by;
            visible_modules.push(VisibleModule {
                slot,
                kind: b.kind,
                hp_ratio: ratio,
            });
            if b.kind == BuildingKind::Turret {
                visible_turret_count += 1;
                let tp = turret_power_of_level(b.level, balance);
                visible_turret_power += tp;
                defense_power += tp;
            } else if b.kind == BuildingKind::Engine {
                visible_engine_count += 1;
            } else if b.kind == BuildingKind::Hq {
                defense_power += (b.level as f32) * 2.0;
            }
        }

        let visible_module_count = visible_modules.len();
        if !center_visible && visible_module_count == 0 {
            continue;
        }

        // При скрытом центре Ядра не выдаём ни точный `(other.x, other.y)`, ни скрытый `hq_level`.
        let perceived_pos = if center_visible {
            Point {
                x: other.x,
                y: other.y,
            }
        } else {
            let n = visible_module_count as f32;
            Point {
                x: vis_x_sum / n,
                y: vis_y_sum / n,
            }
        };
        let perceived_hq_level = center_visible.then(|| other.grid.hq_level());
        let perceived_zr = movement::zone_radius(perceived_hq_level.unwrap_or(1), balance);

        // Добавляем вклад видимых защитных дронов этой базы рядом с её видимым положением.
        let def_r = perceived_zr + balance.ai.tactics.defense_scan_extra_px;
        for d in &world.drones.items {
            if d.owner_id == other_id
                && (d.x - perceived_pos.x).hypot(d.y - perceived_pos.y) <= def_r
                && is_point_visible(d.x, d.y, vision, pad)
            {
                defense_power += drone_power(d.kind, balance);
            }
        }

        let visible_hp_ratio = if max_hp_sum > 0.0 {
            hp_sum / max_hp_sum
        } else {
            1.0
        };

        result.push(VisibleBase {
            id: other_id,
            pos: perceived_pos,
            center_visible,
            hq_level: perceived_hq_level,
            zone_radius: perceived_zr,
            is_hive: other.is_hive(),
            has_shield: other.combat.has_shield(),
            visible_modules,
            visible_turret_count,
            visible_engine_count,
            visible_module_count,
            visible_turret_power,
            visible_defense_power: defense_power,
            visible_hp_ratio,
        });
    }
    result
}

/// Легальное исключение Топ-3: строго координаты `(x, y)` 3 лучших не-Ульев (без `player_id` и щита).
fn collect_top_leader_points(
    world: &WorldState,
    my_id: u32,
    balance: &BalanceConfig,
) -> Vec<Point> {
    let min_score = balance.world.minimap_leader_min_score;
    let mut ranked: Vec<&PlayerBase> = world
        .bases
        .values()
        .filter(|b| !b.is_hive() && b.score >= min_score)
        .collect();
    ranked.sort_by(|a, b| b.score.total_cmp(&a.score));
    ranked
        .into_iter()
        .take(3)
        .filter(|b| b.id != my_id)
        .map(|b| Point { x: b.x, y: b.y })
        .collect()
}

/// Легальное исключение `intruder_ping`: координаты высокотировых дронов во внутренних кольцах.
fn collect_intruder_ping_points(
    world: &WorldState,
    my_id: u32,
    balance: &BalanceConfig,
) -> Vec<Point> {
    let mut pings = Vec::new();
    for d in &world.drones.items {
        if d.owner_id == my_id {
            continue;
        }
        let Some(owner) = world.bases.get(&d.owner_id) else {
            continue;
        };
        if owner.combat.shield.is_ring_pressure_immune() {
            continue;
        }
        let min_border = movement::min_ring_border(owner.grid.hq_level(), balance);
        if min_border > 0.0 && d.x.hypot(d.y) < min_border {
            pings.push(Point { x: d.x, y: d.y });
        }
    }
    pings
}

/// Обновляет память тумана войны: старит записи по `memory_ttl_sec`, мгновенно очищает пустые
/// точки в прямом обзоре и не затирает известные данные при частичном обзоре края базы.
fn update_seen_bases(
    world: &WorldState,
    visible_bases: &[VisibleBase],
    vision: &[VisionArea],
    pad: f32,
    seen_bases: &mut BTreeMap<u32, SeenBase>,
    dt_sec: f32,
    balance: &BalanceConfig,
) {
    let ttl = balance.ai.tactics.memory_ttl_sec;
    seen_bases.retain(|&other_id, entry| {
        entry.age_sec += dt_sec;
        if entry.age_sec > ttl {
            return false;
        }
        // Если последняя известная точка попала в прямой обзор, проверяем, стоит ли там база.
        if is_point_visible(entry.pos.x, entry.pos.y, vision, pad) {
            let still_there = visible_bases.iter().any(|vb| {
                vb.id == other_id
                    && (vb.pos.x - entry.pos.x).hypot(vb.pos.y - entry.pos.y)
                        <= movement::zone_radius(entry.hq_level, balance) + pad
            });
            still_there && world.bases.contains_key(&other_id)
        } else {
            true
        }
    });

    for vb in visible_bases {
        if vb.center_visible {
            let hq_level = vb.hq_level.unwrap_or(1);
            seen_bases.insert(
                vb.id,
                SeenBase {
                    pos: vb.pos,
                    hq_level,
                    hp_ratio: vb.visible_hp_ratio,
                    turret_count: vb.visible_turret_count,
                    defense_power: vb.visible_defense_power,
                    has_shield: vb.has_shield,
                    is_hive: vb.is_hive,
                    age_sec: 0.0,
                },
            );
        } else if let Some(existing) = seen_bases.get_mut(&vb.id) {
            // Частичный обзор края: освежаем время, не затирая известные `hq_level`, `hp_ratio` и оборону.
            existing.age_sec = 0.0;
            existing.has_shield = vb.has_shield;
            existing.turret_count = existing.turret_count.max(vb.visible_turret_count);
            existing.defense_power = existing.defense_power.max(vb.visible_defense_power);
        } else {
            let floor_def = if vb.is_hive {
                balance.ai.tactics.hive_min_defense_power
            } else {
                vb.visible_defense_power.max(balance.ai.tactics.turret_power[0])
            };
            seen_bases.insert(
                vb.id,
                SeenBase {
                    pos: vb.pos,
                    hq_level: 1,
                    hp_ratio: vb.visible_hp_ratio,
                    turret_count: vb.visible_turret_count.max(1),
                    defense_power: floor_def,
                    has_shield: vb.has_shield,
                    is_hive: vb.is_hive,
                    age_sec: 0.0,
                },
            );
        }
    }
}
