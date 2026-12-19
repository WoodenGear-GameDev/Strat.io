//! Граница честного восприятия PvP-бота (`docs/network_and_meta.md` §3).
//! Это единственный модуль внутри `ai/pvp_bot/`, который принимает `&WorldState`.
//! Фильтрация арены идёт строго через `crate::vision` (единый источник правды с сервером).

use std::collections::BTreeMap;

use crate::arena;
use crate::config::BalanceConfig;
use crate::types::{BuildingKind, DroneKind, SlotId};
use crate::vision::{self, VisionArea};
use crate::world::{DroneState, PlayerBase, WorldState};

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
    pub owner_id: u32,
    pub kind: DroneKind,
    pub state: DroneState,
    pub pos: Point,
}

/// Видимый прямо сейчас энергетический кристалл (прошедший фильтр тумана войны).
#[derive(Clone, Copy)]
pub struct VisibleCrystal {
    pub id: u32,
    pub pos: Point,
    pub is_large: bool,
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

/// Видимая прямо сейчас чужая база (прошедшая фильтр `vision::collect_player_vision + server_fog_pad`).
pub struct VisibleBase {
    pub id: u32,
    pub pos: Point,
    /// `true`, только если сам центр/слот Ядра `(0, 0)` находится в круге обзора.
    pub center_visible: bool,
    /// Уровень Ядра доступен только когда виден слот Ядра (`center_visible == true`).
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
/// Все модули принятия решений работают строго с `&BotView` и не имеют доступа к `&WorldState`.
pub struct BotView<'a> {
    pub me: &'a PlayerBase,
    pub vision: Vec<VisionArea>,
    pub my_drones: Vec<VisibleDrone>,
    pub enemy_drones: Vec<VisibleDrone>,
    pub visible_bases: Vec<VisibleBase>,
    pub attractors: Vec<VisibleAttractor>,
    pub crystals: Vec<VisibleCrystal>,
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
    let vision_areas = vision::collect_player_vision(
        me.id,
        me.x,
        me.y,
        &me.grid,
        &world.drones.items,
        balance,
    );
    let pad = balance.world.server_fog_pad;
    let (my_drones, enemy_drones) = collect_visible_drones(world, me.id, &vision_areas, pad);
    let visible_bases = collect_visible_bases(world, me, &enemy_drones, &vision_areas, pad, balance);
    update_seen_bases(world, &visible_bases, &vision_areas, pad, seen_bases, dt_sec, balance);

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
    let crystals = world
        .crystals
        .items
        .iter()
        .filter(|c| c.hp > 0.0 && vision::is_circle_visible(c.x, c.y, c.radius + pad, &vision_areas))
        .map(|c| VisibleCrystal {
            id: c.id,
            pos: Point { x: c.x, y: c.y },
            is_large: c.is_large,
        })
        .collect();
    let red_fog = world
        .combat
        .red_fog
        .iter()
        .map(|spot| Point { x: spot.x, y: spot.y })
        .collect();
    let top_leaders = vision::collect_top_leaders(world, balance)
        .into_iter()
        .filter(|leader| leader.player_id != me.id)
        .map(|leader| Point { x: leader.x, y: leader.y })
        .collect();
    let intruder_pings = vision::collect_intruder_pings(world, balance)
        .into_iter()
        .filter(|ping| ping.owner_id != me.id)
        .map(|ping| Point { x: ping.x, y: ping.y })
        .collect();

    BotView {
        me,
        vision: vision_areas,
        my_drones,
        enemy_drones,
        visible_bases,
        attractors,
        crystals,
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

/// Собирает всех своих дронов и только видимых вражеских дронов (`vision + pad`).
fn collect_visible_drones(
    world: &WorldState,
    my_id: u32,
    vision_areas: &[VisionArea],
    pad: f32,
) -> (Vec<VisibleDrone>, Vec<VisibleDrone>) {
    let mut mine = Vec::new();
    let mut enemies = Vec::new();
    for d in &world.drones.items {
        let entry = VisibleDrone {
            owner_id: d.owner_id,
            kind: d.kind,
            state: d.state,
            pos: Point { x: d.x, y: d.y },
        };
        if d.owner_id == my_id {
            mine.push(entry);
        } else if vision::is_point_visible(d.x, d.y, vision_areas, pad) {
            enemies.push(entry);
        }
    }
    (mine, enemies)
}

/// Собирает все чужие базы, у которых виден центр либо хотя бы один живой модуль.
fn collect_visible_bases(
    world: &WorldState,
    me: &PlayerBase,
    enemy_drones: &[VisibleDrone],
    vision_areas: &[VisionArea],
    pad: f32,
    balance: &BalanceConfig,
) -> Vec<VisibleBase> {
    let hex_size = balance.world.hex_size;
    let mut result = Vec::new();

    for (&other_id, other) in &world.bases {
        if other_id == me.id {
            continue;
        }
        let center_visible = vision::is_point_visible(other.x, other.y, vision_areas, pad);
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
            let (bx, by) = arena::slot_world_pos(other.x, other.y, slot, hex_size);
            if !vision::is_point_visible(bx, by, vision_areas, pad) {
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
        let perceived_zr = arena::zone_radius(perceived_hq_level.unwrap_or(1), balance);

        // Добавляем вклад видимых защитных дронов этой базы рядом с её видимым положением.
        let def_r = perceived_zr + balance.ai.tactics.defense_scan_extra_px;
        for d in enemy_drones {
            if d.owner_id == other_id
                && (d.pos.x - perceived_pos.x).hypot(d.pos.y - perceived_pos.y) <= def_r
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

/// Обновляет память тумана войны: старит записи по `memory_ttl_sec`, мгновенно очищает пустые
/// точки в прямом обзоре и не затирает известные данные при частичном обзоре края базы.
fn update_seen_bases(
    world: &WorldState,
    visible_bases: &[VisibleBase],
    vision_areas: &[VisionArea],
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
        if vision::is_point_visible(entry.pos.x, entry.pos.y, vision_areas, pad) {
            let still_there = visible_bases.iter().any(|vb| {
                vb.id == other_id
                    && (vb.pos.x - entry.pos.x).hypot(vb.pos.y - entry.pos.y)
                        <= arena::zone_radius(entry.hq_level, balance) + pad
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
