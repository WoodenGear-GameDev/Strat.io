//! Read-only слой выбора боевых целей, проверки LoS и авто-перевода фокуса к Ядру (`docs/architecture.md` §8).
//! Не мутирует `WorldState` и лежит ниже `drone/` и `combat/`, полностью разрывая цикл `drone ↔ combat`.

mod los;
mod profile;

use std::collections::BTreeMap;

use crate::arena;
use crate::config::BalanceConfig;
use crate::spatial::{QueryStamp, SpatialGrid};
use stratio_types::{BuildingKind, OrderTarget, SlotId, StaticTargetRef, TargetSlot};
use crate::world::{Attractor, Crystal, Drone, PlayerBase};

pub(crate) use los::{first_hit_building_on_ray, segment_hits_circle};
pub(crate) use profile::TargetPolicy;

/// Класс брони статичной цели для расчёта множителей урона Рейдера без привязки к типу сущности.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ArmorClass {
    Fortified,
    Generator,
    Light,
}

/// Единая плоская проекция живой статичной цели (здание или активный PvE-объект).
/// Бой работает только с этими полями и локально списывает `hp` для защиты от оверкилла в одном тике.
#[derive(Clone, Copy)]
pub(crate) struct StaticTarget {
    pub target_ref: StaticTargetRef,
    /// `Some(id)` для модулей базы игрока, `None` для нейтральных PvE-объектов.
    pub owner_id: Option<u32>,
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    pub hp: f32,
    pub armor: ArmorClass,
    pub shielded: bool,
    pub is_hq: bool,
}

/// Конкретная боевая цель для `hitscan` (индекс в текущем срезе `drones` или `static_targets`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum CombatTarget {
    /// Вражеский дрон (индекс в текущем срезе `drones`).
    DroneIndex(usize),
    /// Любая статичная цель (индекс в текущем срезе `static_targets`).
    StaticIndex(usize),
}

/// Выбранная цель для движения внутри зоны приказа `SquadTarget::Point`.
#[derive(Clone, Copy)]
pub(crate) struct PointZoneGoal {
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    /// Если цель — вражеское здание, сохраняем его слот, чтобы навигация не считала его преградой.
    pub building: Option<TargetSlot>,
}

/// Единое правило боя дрона для всех систем (`hitscan`, `melee`).
#[derive(Clone, Copy)]
pub(crate) enum DroneCombatMode {
    /// Гарнизон: бьёт вражеских дронов (высший приоритет) и ближайшие кристаллы (здания/Аттракторы игнорируются).
    Garrison,
    /// Отряд в перелёте к `Point`: никого не атакует.
    PointTransit,
    /// Отряд прибыл на `Point`: бьёт любого врага, вошедшего в радиус.
    PointReady,
    /// Абсолютный фокус на статичной цели (`Building` разрешает пробивать любые модули той же базы).
    Focus(StaticTargetRef),
}

impl DroneCombatMode {
    pub(crate) fn allows_drone_hit(self) -> bool {
        matches!(self, Self::Garrison | Self::PointReady)
    }

    /// Проверяет, разрешён ли ближний удар по статичной цели `target_ref` в текущем режиме отряда.
    pub(crate) fn allows_static_hit(self, target_ref: StaticTargetRef) -> bool {
        match self {
            Self::PointReady => true,
            Self::Focus(StaticTargetRef::Building(ts)) => {
                matches!(target_ref, StaticTargetRef::Building(b) if b.owner_id == ts.owner_id)
            }
            Self::Focus(focus) => target_ref == focus,
            Self::Garrison => matches!(target_ref, StaticTargetRef::Crystal(_)),
            Self::PointTransit => false,
        }
    }
}

/// Определяет единый режим боя дрона по его роли (`Garrison`/`Squad`) и приказу владельца.
pub(crate) fn drone_combat_mode(
    drone: &Drone,
    bases: &BTreeMap<u32, PlayerBase>,
    balance: &BalanceConfig,
) -> DroneCombatMode {
    if !drone.state.is_squad() {
        return DroneCombatMode::Garrison;
    }
    let Some(owner) = bases.get(&drone.owner_id) else {
        return DroneCombatMode::Garrison;
    };
    match owner.squad.order.target() {
        Some(OrderTarget::Focus(target_ref)) => DroneCombatMode::Focus(target_ref),
        Some(OrderTarget::Point { x, y }) => {
            if drone.point_ready
                || (x - drone.x).hypot(y - drone.y) <= balance.drones.manual_arrive_radius
            {
                DroneCombatMode::PointReady
            } else {
                DroneCombatMode::PointTransit
            }
        }
        None => DroneCombatMode::Garrison,
    }
}

/// При разрушении сфокусированного вражеского модуля подбирает следующий живой модуль
/// той же базы ближе к её Ядру `(0, 0)` (`find_next_focus_toward_hq`).
pub(crate) fn find_next_focus_toward_hq(
    target_base: &PlayerBase,
    destroyed_slot: SlotId,
    hex_size: f32,
) -> Option<SlotId> {
    let (dx, dy) = arena::slot_world_pos(0.0, 0.0, destroyed_slot, hex_size);
    let mut best_slot: Option<SlotId> = None;
    let mut best_score = f32::INFINITY;

    for (&slot, b) in target_base.grid.buildings() {
        if b.hp <= 0.0 || slot == destroyed_slot {
            continue;
        }
        let (cx, cy) = arena::slot_world_pos(0.0, 0.0, slot, hex_size);
        let score = cx.hypot(cy) * 1.2 + (cx - dx).hypot(cy - dy);
        if score < best_score {
            best_score = score;
            best_slot = Some(slot);
        }
    }
    best_slot
}

/// Собирает плоский список живых статичных целей (здания всех баз + активные Аттракторы + кристаллы)
/// для единого `hitscan`/`melee`-прохода без привязки боевого модуля к доменным структурам.
pub(crate) fn collect_static_targets(
    bases: &BTreeMap<u32, PlayerBase>,
    attractors: &[Attractor],
    crystals: &[Crystal],
    balance: &BalanceConfig,
) -> Vec<StaticTarget> {
    let hex_size = balance.world.hex_size;
    let mut targets = Vec::with_capacity(bases.len() * 8 + attractors.len() + crystals.len());

    for (&owner_id, base) in bases {
        let shielded = base.combat.has_shield();
        for (&slot, b) in base.grid.buildings() {
            if b.hp <= 0.0 {
                continue;
            }
            let (x, y) = arena::slot_world_pos(base.x, base.y, slot, hex_size);
            targets.push(StaticTarget {
                target_ref: StaticTargetRef::Building(TargetSlot { owner_id, slot }),
                owner_id: Some(owner_id),
                x,
                y,
                radius: balance.buildings.spec(b.kind).radius,
                hp: b.hp,
                armor: building_armor_class(b.kind),
                shielded,
                is_hq: b.kind == BuildingKind::Hq,
            });
        }
    }

    for attr in attractors {
        if !attr.is_active() {
            continue;
        }
        targets.push(StaticTarget {
            target_ref: StaticTargetRef::Attractor(attr.id),
            owner_id: None,
            x: attr.x,
            y: attr.y,
            radius: attr.radius,
            hp: attr.hp,
            armor: ArmorClass::Fortified,
            shielded: false,
            is_hq: false,
        });
    }

    for crystal in crystals {
        if crystal.hp <= 0.0 {
            continue;
        }
        targets.push(StaticTarget {
            target_ref: StaticTargetRef::Crystal(crystal.id),
            owner_id: None,
            x: crystal.x,
            y: crystal.y,
            radius: crystal.radius,
            hp: crystal.hp,
            armor: ArmorClass::Light,
            shielded: false,
            is_hq: false,
        });
    }

    targets
}

fn building_armor_class(kind: BuildingKind) -> ArmorClass {
    match kind {
        BuildingKind::Hq | BuildingKind::Turret | BuildingKind::Node => ArmorClass::Fortified,
        BuildingKind::Generator => ArmorClass::Generator,
        BuildingKind::Barracks | BuildingKind::Engine => ArmorClass::Light,
    }
}

/// Единый выбор цели для `hitscan` (Турели и дроны-Стрелки):
/// 1. При `focus = Some(..)` проверяет фокусную цель (для зданий — с лучом LoS); при `!allow_auto` не падает на автовыбор.
/// 2. Если `allow_buildings_and_attractors && policy.prefers_buildings_first()`:
///    вражеское здание (LoS) → маяк (Аттрактор) → вражеский дрон по `policy` → кристалл.
/// 3. Иначе: вражеский дрон по `policy` → (здания/нейтралы или кристаллы).
#[allow(clippy::too_many_arguments)]
pub(crate) fn pick_hitscan_target(
    owner_id: u32,
    from_x: f32,
    from_y: f32,
    range: f32,
    focus: Option<StaticTargetRef>,
    allow_auto: bool,
    allow_buildings_and_attractors: bool,
    policy: TargetPolicy,
    bases: &BTreeMap<u32, PlayerBase>,
    drones: &[Drone],
    static_targets: &[StaticTarget],
    drone_grid: &SpatialGrid<usize>,
    static_grid: &SpatialGrid<usize>,
    stamp: &mut QueryStamp,
    query_buf: &mut Vec<usize>,
    balance: &BalanceConfig,
) -> Option<CombatTarget> {
    if let Some(target_ref) = focus {
        let idx = match target_ref {
            StaticTargetRef::Building(ts) => resolve_focused_static(
                owner_id,
                ts,
                from_x,
                from_y,
                range,
                bases,
                static_targets,
                balance,
            ),
            StaticTargetRef::Attractor(_) | StaticTargetRef::Crystal(_) => {
                find_specific_static(target_ref, from_x, from_y, range, static_targets)
            }
        };
        if let Some(idx) = idx {
            return Some(CombatTarget::StaticIndex(idx));
        }
        if !allow_auto {
            return None;
        }
    }

    if !allow_auto {
        return None;
    }

    if allow_buildings_and_attractors && policy.prefers_buildings_first() {
        if let Some(idx) = pick_nearest_enemy_building(
            owner_id,
            from_x,
            from_y,
            range,
            bases,
            static_targets,
            static_grid,
            stamp,
            query_buf,
            balance,
        )
        .or_else(|| {
            find_nearest_attractor_static(
                from_x,
                from_y,
                range,
                static_targets,
                static_grid,
                stamp,
                query_buf,
            )
        }) {
            return Some(CombatTarget::StaticIndex(idx));
        }

        if let Some(idx) = pick_enemy_drone_by_policy(
            owner_id, from_x, from_y, range, policy, drones, drone_grid, stamp, query_buf,
        ) {
            return Some(CombatTarget::DroneIndex(idx));
        }

        return find_nearest_crystal_static(
            from_x,
            from_y,
            range,
            static_targets,
            static_grid,
            stamp,
            query_buf,
        )
        .map(CombatTarget::StaticIndex);
    }

    if let Some(idx) = pick_enemy_drone_by_policy(
        owner_id, from_x, from_y, range, policy, drones, drone_grid, stamp, query_buf,
    ) {
        return Some(CombatTarget::DroneIndex(idx));
    }

    if allow_buildings_and_attractors {
        pick_nearest_enemy_building(
            owner_id,
            from_x,
            from_y,
            range,
            bases,
            static_targets,
            static_grid,
            stamp,
            query_buf,
            balance,
        )
        .or_else(|| {
            find_nearest_neutral_static(
                from_x,
                from_y,
                range,
                static_targets,
                static_grid,
                stamp,
                query_buf,
            )
        })
        .map(CombatTarget::StaticIndex)
    } else {
        find_nearest_crystal_static(
            from_x,
            from_y,
            range,
            static_targets,
            static_grid,
            stamp,
            query_buf,
        )
        .map(CombatTarget::StaticIndex)
    }
}

#[allow(clippy::too_many_arguments)]
fn pick_nearest_enemy_building(
    owner_id: u32,
    from_x: f32,
    from_y: f32,
    range: f32,
    bases: &BTreeMap<u32, PlayerBase>,
    static_targets: &[StaticTarget],
    static_grid: &SpatialGrid<usize>,
    stamp: &mut QueryStamp,
    query_buf: &mut Vec<usize>,
    balance: &BalanceConfig,
) -> Option<usize> {
    static_grid.query_circle_stamped(from_x, from_y, range, stamp, query_buf);
    let mut best: Option<(TargetSlot, f32)> = None;
    for &idx in query_buf.iter() {
        let target = &static_targets[idx];
        if target.hp <= 0.0 || target.shielded || target.owner_id.is_none_or(|id| id == owner_id) {
            continue;
        }
        let StaticTargetRef::Building(ts) = target.target_ref else {
            continue;
        };
        let dist = (target.x - from_x).hypot(target.y - from_y);
        if dist <= range + target.radius && best.is_none_or(|(_, best_d)| dist < best_d) {
            best = Some((ts, dist));
        }
    }
    let (ts, _) = best?;
    resolve_focused_static(owner_id, ts, from_x, from_y, range, bases, static_targets, balance)
}

#[allow(clippy::too_many_arguments)]
fn resolve_focused_static(
    owner_id: u32,
    focus: TargetSlot,
    from_x: f32,
    from_y: f32,
    range: f32,
    bases: &BTreeMap<u32, PlayerBase>,
    static_targets: &[StaticTarget],
    balance: &BalanceConfig,
) -> Option<usize> {
    if focus.owner_id == owner_id {
        return None;
    }
    let target_base = bases.get(&focus.owner_id)?;
    if target_base.combat.has_shield() {
        return None;
    }
    let hit_slot =
        los::first_hit_building_on_ray(from_x, from_y, target_base, focus.slot, balance)?;
    let hit_ref = StaticTargetRef::Building(TargetSlot {
        owner_id: focus.owner_id,
        slot: hit_slot,
    });
    find_specific_static(hit_ref, from_x, from_y, range, static_targets)
}

fn find_specific_static(
    target_ref: StaticTargetRef,
    from_x: f32,
    from_y: f32,
    range: f32,
    static_targets: &[StaticTarget],
) -> Option<usize> {
    static_targets.iter().enumerate().find_map(|(idx, target)| {
        if target.target_ref != target_ref || target.hp <= 0.0 || target.shielded {
            return None;
        }
        let max_d = range + target.radius;
        let dist_sq = (target.x - from_x).powi(2) + (target.y - from_y).powi(2);
        (dist_sq <= max_d * max_d).then_some(idx)
    })
}

fn find_nearest_neutral_static(
    from_x: f32,
    from_y: f32,
    range: f32,
    static_targets: &[StaticTarget],
    static_grid: &SpatialGrid<usize>,
    stamp: &mut QueryStamp,
    query_buf: &mut Vec<usize>,
) -> Option<usize> {
    static_grid.query_circle_stamped(from_x, from_y, range, stamp, query_buf);
    let mut best: Option<(usize, f32)> = None;
    for &idx in query_buf.iter() {
        let target = &static_targets[idx];
        if target.owner_id.is_some() || target.hp <= 0.0 {
            continue;
        }
        let max_d = range + target.radius;
        let dist_sq = (target.x - from_x).powi(2) + (target.y - from_y).powi(2);
        if dist_sq <= max_d * max_d && best.is_none_or(|(_, b_sq)| dist_sq < b_sq) {
            best = Some((idx, dist_sq));
        }
    }
    best.map(|(idx, _)| idx)
}

fn find_nearest_attractor_static(
    from_x: f32,
    from_y: f32,
    range: f32,
    static_targets: &[StaticTarget],
    static_grid: &SpatialGrid<usize>,
    stamp: &mut QueryStamp,
    query_buf: &mut Vec<usize>,
) -> Option<usize> {
    static_grid.query_circle_stamped(from_x, from_y, range, stamp, query_buf);
    let mut best: Option<(usize, f32)> = None;
    for &idx in query_buf.iter() {
        let target = &static_targets[idx];
        if !matches!(target.target_ref, StaticTargetRef::Attractor(_)) || target.hp <= 0.0 {
            continue;
        }
        let max_d = range + target.radius;
        let dist_sq = (target.x - from_x).powi(2) + (target.y - from_y).powi(2);
        if dist_sq <= max_d * max_d && best.is_none_or(|(_, b_sq)| dist_sq < b_sq) {
            best = Some((idx, dist_sq));
        }
    }
    best.map(|(idx, _)| idx)
}

fn find_nearest_crystal_static(
    from_x: f32,
    from_y: f32,
    range: f32,
    static_targets: &[StaticTarget],
    static_grid: &SpatialGrid<usize>,
    stamp: &mut QueryStamp,
    query_buf: &mut Vec<usize>,
) -> Option<usize> {
    static_grid.query_circle_stamped(from_x, from_y, range, stamp, query_buf);
    let mut best: Option<(usize, f32)> = None;
    for &idx in query_buf.iter() {
        let target = &static_targets[idx];
        if !matches!(target.target_ref, StaticTargetRef::Crystal(_)) || target.hp <= 0.0 {
            continue;
        }
        let max_d = range + target.radius;
        let dist_sq = (target.x - from_x).powi(2) + (target.y - from_y).powi(2);
        if dist_sq <= max_d * max_d && best.is_none_or(|(_, b_sq)| dist_sq < b_sq) {
            best = Some((idx, dist_sq));
        }
    }
    best.map(|(idx, _)| idx)
}

/// Находит ближайшую к дрону `(drone_x, drone_y)` цель внутри зоны точки `(point_x, point_y)`
/// радиуса `zone_r` с единым приоритетом: вражеский дрон → вражеское здание без щита →
/// нейтральный PvE-объект (Аттрактор / Кристалл).
#[allow(clippy::too_many_arguments)]
pub(crate) fn find_point_zone_goal(
    owner_id: u32,
    drone_x: f32,
    drone_y: f32,
    point_x: f32,
    point_y: f32,
    zone_r: f32,
    policy: TargetPolicy,
    bases: &BTreeMap<u32, PlayerBase>,
    drones: &[Drone],
    attractors: &[Attractor],
    crystals: &[Crystal],
    drone_grid: &SpatialGrid<usize>,
    crystal_grid: &SpatialGrid<usize>,
    stamp: &mut QueryStamp,
    query_buf: &mut Vec<usize>,
    balance: &BalanceConfig,
) -> Option<PointZoneGoal> {
    // Оставляем запас `20` px от границы `manual_arrive_radius`, чтобы ближник у крайней цели
    // не вылетал обратно в `PointTransit`.
    let leash_r = (zone_r - 20.0).max(40.0);

    // 1. Вражеские дроны в зоне точки.
    drone_grid.query_circle_stamped(point_x, point_y, leash_r, stamp, query_buf);
    let mut best_drone: Option<(PointZoneGoal, f32)> = None;
    for &idx in query_buf.iter() {
        let d = &drones[idx];
        if d.owner_id == owner_id || d.hp <= 0.0 {
            continue;
        }
        if (d.x - point_x).hypot(d.y - point_y) > leash_r {
            continue;
        }
        let dist = (d.x - drone_x).hypot(d.y - drone_y);
        let score = dist - policy.drone_bonus(d.kind);
        if best_drone.is_none_or(|(_, bs)| score < bs) {
            best_drone = Some((
                PointZoneGoal {
                    x: d.x,
                    y: d.y,
                    radius: balance.drones.spec(d.kind).radius,
                    building: None,
                },
                score,
            ));
        }
    }
    if let Some((goal, _)) = best_drone {
        return Some(goal);
    }

    // 2. Вражеские здания без щита в зоне точки.
    let hex_size = balance.world.hex_size;
    let mut best_building: Option<(PointZoneGoal, f32)> = None;
    for (&other_id, base) in bases {
        if other_id == owner_id || base.combat.has_shield() {
            continue;
        }
        let welzl = base.grid.welzl();
        if (base.x + welzl.x - point_x).hypot(base.y + welzl.y - point_y) > leash_r + welzl.radius + 32.0
        {
            continue;
        }
        for (&slot, b) in base.grid.buildings() {
            if b.hp <= 0.0 {
                continue;
            }
            let (bx, by) = arena::slot_world_pos(base.x, base.y, slot, hex_size);
            let br = balance.buildings.spec(b.kind).radius;
            if (bx - point_x).hypot(by - point_y) > leash_r + br {
                continue;
            }
            let dist = (bx - drone_x).hypot(by - drone_y);
            if best_building.is_none_or(|(_, bd)| dist < bd) {
                best_building = Some((
                    PointZoneGoal {
                        x: bx,
                        y: by,
                        radius: br,
                        building: Some(TargetSlot {
                            owner_id: other_id,
                            slot,
                        }),
                    },
                    dist,
                ));
            }
        }
    }
    if let Some((goal, _)) = best_building {
        return Some(goal);
    }

    // 3. Нейтральные PvE-объекты (активные Аттракторы и живые Кристаллы) в зоне точки.
    let mut best_neutral: Option<(PointZoneGoal, f32)> = None;
    for attr in attractors {
        if !attr.is_active() || (attr.x - point_x).hypot(attr.y - point_y) > leash_r + attr.radius {
            continue;
        }
        let dist = (attr.x - drone_x).hypot(attr.y - drone_y);
        if best_neutral.is_none_or(|(_, bd)| dist < bd) {
            best_neutral = Some((
                PointZoneGoal {
                    x: attr.x,
                    y: attr.y,
                    radius: attr.radius,
                    building: None,
                },
                dist,
            ));
        }
    }
    crystal_grid.query_circle_stamped(point_x, point_y, leash_r, stamp, query_buf);
    for &idx in query_buf.iter() {
        let c = &crystals[idx];
        if c.hp <= 0.0 || (c.x - point_x).hypot(c.y - point_y) > leash_r + c.radius {
            continue;
        }
        let dist = (c.x - drone_x).hypot(c.y - drone_y);
        if best_neutral.is_none_or(|(_, bd)| dist < bd) {
            best_neutral = Some((
                PointZoneGoal {
                    x: c.x,
                    y: c.y,
                    radius: c.radius,
                    building: None,
                },
                dist,
            ));
        }
    }
    best_neutral.map(|(goal, _)| goal)
}

/// Гарнизон (Фаза 3): ближайший вражеский дрон в `search_r` (строго внутри поводка `leash` от центра Вельцля),
/// иначе ближайший живой кристалл в `welzl_r + manual_arrive_radius`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn find_garrison_goal(
    drone: &Drone,
    base: &PlayerBase,
    drones: &[Drone],
    crystals: &[Crystal],
    drone_grid: &SpatialGrid<usize>,
    crystal_grid: &SpatialGrid<usize>,
    stamp: &mut QueryStamp,
    query_buf: &mut Vec<usize>,
    ally_buf: &mut Vec<usize>,
    balance: &BalanceConfig,
) -> Option<PointZoneGoal> {
    let spec = balance.drones.spec(drone.kind);
    let policy = TargetPolicy::for_drone(drone.kind);
    let welzl = base.grid.welzl();
    let (wcx, wcy) = (base.x + welzl.x, base.y + welzl.y);
    let alarm = base.combat.last_attacked_sec <= balance.drones.garrison_alarm_sec;
    let leash = welzl.radius + balance.drones.garrison_alarm_extra_radius;
    let close_r = welzl.radius + 110.0;
    let search_r = if alarm { leash } else { spec.aggro_range };
    let min_border = arena::min_ring_border(base.grid.hq_level(), balance);

    // Две ступени приоритета: если враг уже в критической зоне у стен базы (`close_r`),
    // выбираем цель только среди таких врагов по дистанции до центра базы; иначе — в `search_r`.
    // Мягкий anti-overkill (+28 px за каждого более близкого своего гарнизонного дрона) делит оборону.
    drone_grid.query_circle_stamped(wcx, wcy, leash, stamp, query_buf);
    let mut best_close: Option<(PointZoneGoal, f32)> = None;
    let mut best_normal: Option<(PointZoneGoal, f32)> = None;
    for &idx in query_buf.iter() {
        let d = &drones[idx];
        if d.owner_id == drone.owner_id || d.hp <= 0.0 {
            continue;
        }
        if min_border > 0.0 && d.x.hypot(d.y) < min_border {
            continue;
        }
        let dist_to_base = (d.x - wcx).hypot(d.y - wcy);
        if dist_to_base > leash {
            continue;
        }
        let dist_to_drone = (d.x - drone.x).hypot(d.y - drone.y);
        let is_close = dist_to_base <= close_r;
        if !is_close && (best_close.is_some() || dist_to_drone > search_r) {
            continue;
        }

        drone_grid.query_circle_stamped(d.x, d.y, dist_to_drone, stamp, ally_buf);
        let closer_allies = ally_buf
            .iter()
            .filter(|&&ally_idx| {
                let ally = &drones[ally_idx];
                ally.id != drone.id
                    && ally.owner_id == drone.owner_id
                    && ally.hp > 0.0
                    && !ally.state.is_squad()
                    && (d.x - ally.x).hypot(d.y - ally.y) + 1e-3 < dist_to_drone
            })
            .count();
        let penalty = (closer_allies as f32) * 28.0;
        let goal = PointZoneGoal {
            x: d.x,
            y: d.y,
            radius: 0.0,
            building: None,
        };

        if is_close {
            let score = dist_to_base + penalty - policy.drone_bonus(d.kind);
            if best_close.is_none_or(|(_, bd)| score < bd) {
                best_close = Some((goal, score));
            }
        } else {
            let score = dist_to_drone + penalty - policy.drone_bonus(d.kind);
            if best_normal.is_none_or(|(_, bd)| score < bd) {
                best_normal = Some((goal, score));
            }
        }
    }
    if let Some((goal, _)) = best_close.or(best_normal) {
        return Some(goal);
    }

    let crystal_leash = welzl.radius + balance.drones.manual_arrive_radius;
    crystal_grid.query_circle_stamped(wcx, wcy, crystal_leash, stamp, query_buf);
    let mut best_crystal: Option<(PointZoneGoal, f32)> = None;
    for &idx in query_buf.iter() {
        let c = &crystals[idx];
        if c.hp <= 0.0 || (c.x - wcx).hypot(c.y - wcy) > crystal_leash {
            continue;
        }
        if min_border > 0.0 && c.x.hypot(c.y) < min_border {
            continue;
        }
        let dist_sq = (c.x - drone.x).powi(2) + (c.y - drone.y).powi(2);
        if best_crystal.is_none_or(|(_, best_sq)| dist_sq < best_sq) {
            best_crystal = Some((
                PointZoneGoal {
                    x: c.x,
                    y: c.y,
                    radius: c.radius,
                    building: None,
                },
                dist_sq,
            ));
        }
    }
    best_crystal.map(|(goal, _)| goal)
}

/// Выбирает вражеского дрона в радиусе `range` по заданной политике `TargetPolicy`.
/// Для `Cluster` считает число других вражеских дронов в `range`, попавших в `splash_radius`.
#[allow(clippy::too_many_arguments)]
fn pick_enemy_drone_by_policy(
    owner_id: u32,
    from_x: f32,
    from_y: f32,
    range: f32,
    policy: TargetPolicy,
    drones: &[Drone],
    drone_grid: &SpatialGrid<usize>,
    stamp: &mut QueryStamp,
    query_buf: &mut Vec<usize>,
) -> Option<usize> {
    if let TargetPolicy::Cluster { splash_radius } = policy
        && splash_radius > 0.0
    {
        let query_range = range + splash_radius;
        drone_grid.query_circle_stamped(from_x, from_y, query_range, stamp, query_buf);
        let splash_sq = splash_radius * splash_radius;
        let splash_neighbors: Vec<(usize, f32, f32, f32)> = query_buf
            .iter()
            .filter_map(|&idx| {
                let d = &drones[idx];
                if d.owner_id == owner_id || d.hp <= 0.0 {
                    return None;
                }
                let dist = (d.x - from_x).hypot(d.y - from_y);
                (dist <= query_range).then_some((idx, d.x, d.y, dist))
            })
            .collect();

        let mut best: Option<(usize, usize, f32)> = None;
        for &(idx, ax, ay, dist) in &splash_neighbors {
            if dist > range {
                continue;
            }
            let cluster_count = splash_neighbors
                .iter()
                .filter(|&&(other_idx, bx, by, _)| {
                    other_idx != idx && (bx - ax).powi(2) + (by - ay).powi(2) <= splash_sq
                })
                .count();
            if best.is_none_or(|(_, best_count, best_d)| {
                cluster_count > best_count || (cluster_count == best_count && dist < best_d)
            }) {
                best = Some((idx, cluster_count, dist));
            }
        }
        return best.map(|(idx, _, _)| idx);
    }

    drone_grid.query_circle_stamped(from_x, from_y, range, stamp, query_buf);

    let mut best: Option<(usize, f32)> = None;
    for &idx in query_buf.iter() {
        let d = &drones[idx];
        if d.owner_id == owner_id || d.hp <= 0.0 {
            continue;
        }
        let dist = (d.x - from_x).hypot(d.y - from_y);
        if dist <= range {
            let score = dist - policy.drone_bonus(d.kind);
            if best.is_none_or(|(_, bs)| score < bs) {
                best = Some((idx, score));
            }
        }
    }
    best.map(|(idx, _)| idx)
}
