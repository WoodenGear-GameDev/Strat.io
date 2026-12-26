//! Граница честного восприятия PvP-бота (`docs/network_and_meta.md` §3).
//! Это единственный модуль внутри `ai/pvp_bot/`, который принимает `&WorldState`.
//! Фильтрация арены идёт строго через `crate::vision` (единый источник правды с сервером).

use std::collections::BTreeMap;

use crate::arena;
use crate::config::BalanceConfig;
use crate::spatial::{QueryStamp, SpatialGrid};
use stratio_types::{BuildingKind, DroneKind, SlotId};
use crate::vision::{self, VisionArea};
use crate::world::{DroneState, PlayerBase, WorldState};

use super::power;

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
    pub has_shield: bool,
    pub visible_modules: Vec<VisibleModule>,
    pub visible_turret_count: usize,
    pub visible_engine_count: usize,
    pub visible_module_count: usize,
    pub visible_defense_power: f32,
    /// Средняя доля HP, посчитанная **строго по видимым модулям** (без скрытых).
    pub visible_hp_ratio: f32,
}

/// Запись о замеченной базе в личной памяти тумана войны бота.
#[derive(Clone)]
pub struct SeenBase {
    pub pos: Point,
    pub hq_level: u8,
    pub hp_ratio: f32,
    pub turret_count: usize,
    pub defense_power: f32,
    pub has_shield: bool,
    pub age_sec: f32,
    /// Кэш 1-шагового BFS-каскада (пересчитывается в `target_select.rs` только при смене числа видимых модулей).
    pub cascade_visible_count: usize,
    pub cascade_gains: Vec<(SlotId, u8)>,
}

/// Отфильтрованный срез мира для одного PvP-бота.
/// Все модули принятия решений работают строго с `&BotView` и не имеют доступа к `&WorldState`.
pub struct BotView<'a> {
    pub me: &'a PlayerBase,
    pub vision: Vec<VisionArea>,
    /// Длина префикса `vision` только от своей базы и дронов (без подсветки маяков, как в `teleport.rs`).
    pub player_vision_len: usize,
    pub my_drones: Vec<VisibleDrone>,
    pub enemy_drones: Vec<VisibleDrone>,
    pub visible_bases: Vec<VisibleBase>,
    pub attractors: Vec<VisibleAttractor>,
    pub crystals: Vec<VisibleCrystal>,
    pub red_fog: Vec<Point>,
}

impl<'a> BotView<'a> {
    /// Собственный обзор бота (база + Узлы + свои дроны) без кругов подсветки Аттракторов.
    pub fn player_vision(&self) -> &[VisionArea] {
        &self.vision[..self.player_vision_len.min(self.vision.len())]
    }
}

/// Строит честный срез `BotView` для бота `me` поверх единого `vision::collect_visible_world`
/// и обновляет его память `seen_bases`.
#[allow(clippy::too_many_arguments)]
pub fn build_view<'a>(
    world: &WorldState,
    me: &'a PlayerBase,
    drone_grid: &SpatialGrid<usize>,
    crystal_grid: &SpatialGrid<usize>,
    stamp: &mut QueryStamp,
    seen_bases: &mut BTreeMap<u32, SeenBase>,
    dt_sec: f32,
    balance: &BalanceConfig,
) -> BotView<'a> {
    let pad = balance.world.server_fog_pad;
    let visible =
        vision::collect_visible_world(me.id, world, drone_grid, crystal_grid, stamp, balance)
            .expect("база живого PvP-бота должна присутствовать в world.bases");
    let (my_drones, enemy_drones) = split_visible_drones(world, me.id, &visible.drone_indices);
    let visible_bases = collect_visible_bases(
        world,
        me,
        &visible.base_ids,
        &enemy_drones,
        &visible.vision,
        pad,
        balance,
    );
    update_seen_bases(world, &visible_bases, &visible.vision, pad, seen_bases, dt_sec, balance);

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
    let crystals = visible
        .crystal_indices
        .iter()
        .map(|&idx| {
            let c = &world.crystals.items[idx];
            VisibleCrystal {
                id: c.id,
                pos: Point { x: c.x, y: c.y },
                is_large: c.is_large,
            }
        })
        .collect();
    let red_fog = world
        .combat
        .red_fog
        .iter()
        .map(|spot| Point { x: spot.x, y: spot.y })
        .collect();

    BotView {
        me,
        vision: visible.vision,
        player_vision_len: visible.player_vision_len,
        my_drones,
        enemy_drones,
        visible_bases,
        attractors,
        crystals,
        red_fog,
    }
}

/// Делит уже отфильтрованные `visible.drone_indices` на своих и вражеских дронов.
fn split_visible_drones(
    world: &WorldState,
    my_id: u32,
    drone_indices: &[usize],
) -> (Vec<VisibleDrone>, Vec<VisibleDrone>) {
    let mut mine = Vec::new();
    let mut enemies = Vec::new();
    for &idx in drone_indices {
        let d = &world.drones.items[idx];
        let entry = VisibleDrone {
            owner_id: d.owner_id,
            kind: d.kind,
            state: d.state,
            pos: Point { x: d.x, y: d.y },
        };
        if d.owner_id == my_id {
            mine.push(entry);
        } else {
            enemies.push(entry);
        }
    }
    (mine, enemies)
}

/// Собирает все чужие базы из отфильтрованного `visible_base_ids`, у которых виден центр либо хотя бы один живой модуль.
fn collect_visible_bases(
    world: &WorldState,
    me: &PlayerBase,
    visible_base_ids: &[u32],
    enemy_drones: &[VisibleDrone],
    vision_areas: &[VisionArea],
    pad: f32,
    balance: &BalanceConfig,
) -> Vec<VisibleBase> {
    let hex_size = balance.world.hex_size;
    let mut result = Vec::new();

    for &other_id in visible_base_ids {
        if other_id == me.id {
            continue;
        }
        let Some(other) = world.bases.get(&other_id) else {
            continue;
        };
        let center_visible = vision::is_point_visible(other.x, other.y, vision_areas, pad);
        let mut visible_modules = Vec::new();
        let mut visible_turret_count = 0usize;
        let mut visible_engine_count = 0usize;
        let mut turret_sum = 0.0_f32;
        let mut hq_level_visible = 0u8;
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
                turret_sum += power::turret_power(b.level, balance);
            } else if b.kind == BuildingKind::Engine {
                visible_engine_count += 1;
            } else if b.kind == BuildingKind::Hq {
                hq_level_visible = b.level;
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
        let def_r = perceived_zr + balance.ai.missions.defense_scan_extra_px;
        let nearby_drone_power: f32 = enemy_drones
            .iter()
            .filter(|d| {
                d.owner_id == other_id
                    && (d.pos.x - perceived_pos.x).hypot(d.pos.y - perceived_pos.y) <= def_r
            })
            .map(|d| power::drone_power(d.kind, balance))
            .sum();
        let defense_power =
            power::base_defense_power(turret_sum, nearby_drone_power, hq_level_visible);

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
            has_shield: other.combat.has_shield(),
            visible_modules,
            visible_turret_count,
            visible_engine_count,
            visible_module_count,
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
    let ttl = balance.ai.missions.memory_ttl_sec;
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
            if let Some(existing) = seen_bases.get_mut(&vb.id) {
                // Обновляем на месте, сохраняя кэш `cascade_visible_count` / `cascade_gains`.
                existing.pos = vb.pos;
                existing.hq_level = hq_level;
                existing.hp_ratio = vb.visible_hp_ratio;
                existing.turret_count = vb.visible_turret_count;
                existing.defense_power = vb.visible_defense_power;
                existing.has_shield = vb.has_shield;
                existing.age_sec = 0.0;
            } else {
                seen_bases.insert(
                    vb.id,
                    SeenBase {
                        pos: vb.pos,
                        hq_level,
                        hp_ratio: vb.visible_hp_ratio,
                        turret_count: vb.visible_turret_count,
                        defense_power: vb.visible_defense_power,
                        has_shield: vb.has_shield,
                        age_sec: 0.0,
                        cascade_visible_count: 0,
                        cascade_gains: Vec::new(),
                    },
                );
            }
        } else if let Some(existing) = seen_bases.get_mut(&vb.id) {
            // Частичный обзор края: освежаем время, не затирая известные `hq_level`, `hp_ratio` и оборону.
            existing.age_sec = 0.0;
            existing.has_shield = vb.has_shield;
            existing.turret_count = existing.turret_count.max(vb.visible_turret_count);
            existing.defense_power = existing.defense_power.max(vb.visible_defense_power);
        } else {
            let floor_def = vb
                .visible_defense_power
                .max(balance.ai.missions.turret_power[0]);
            seen_bases.insert(
                vb.id,
                SeenBase {
                    pos: vb.pos,
                    hq_level: 1,
                    hp_ratio: vb.visible_hp_ratio,
                    turret_count: vb.visible_turret_count.max(1),
                    defense_power: floor_def,
                    has_shield: vb.has_shield,
                    age_sec: 0.0,
                    cascade_visible_count: 0,
                    cascade_gains: Vec::new(),
                },
            );
        }
    }
}
