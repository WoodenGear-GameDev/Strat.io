//! Read-only слой выбора боевых целей, проверки LoS и авто-перевода фокуса к Ядру (`docs/architecture.md` §8).
//! Не мутирует `WorldState` и лежит ниже `drone/` и `combat/`, полностью разрывая цикл `drone ↔ combat`.

mod los;

use std::collections::BTreeMap;

use crate::arena;
use crate::config::BalanceConfig;
use crate::grid;
use crate::types::{BuildingKind, DroneKind, SlotId, TargetSlot};
use crate::world::{Attractor, Crystal, Drone, PlayerBase, SquadTarget};

pub(crate) use los::{first_hit_building_on_ray, segment_hits_circle};

/// Класс брони статичной цели для расчёта множителей урона Рейдера без привязки к типу сущности.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ArmorClass {
    Fortified,
    Generator,
    Light,
}

/// Ссылка на исходную статичную сущность мира для возврата нанесённого урона после боя.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum StaticTargetRef {
    Building(TargetSlot),
    Attractor(u32),
    Crystal(u32),
}

/// Единая плоская проекция живой статичной цели (здание или активный PvE-объект).
/// Бой работает только с этими полями и локально списывает `hp` для защиты от оверкилла в одном тике.
#[derive(Clone, Copy)]
pub(crate) struct StaticTarget {
    pub target_ref: StaticTargetRef,
    /// `Some(id)` для модулей базы игрока/Улья, `None` для нейтральных PvE-объектов.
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

/// Единое правило боя дрона для всех систем (`hitscan`, `melee`, `attractor_combat`).
#[derive(Clone, Copy)]
pub(crate) enum DroneCombatMode {
    /// Гарнизон: бьёт вражеских дронов (высший приоритет) и ближайшие кристаллы (здания/Аттракторы игнорируются).
    Garrison,
    /// Отряд в перелёте к `Point`: никого не атакует.
    PointTransit,
    /// Отряд прибыл на `Point`: бьёт любого врага, вошедшего в радиус.
    PointReady,
    /// Абсолютный фокус на конкретном вражеском модуле (и его базе при пробитии преграды).
    Entity(TargetSlot),
    /// Абсолютный фокус на конкретном Аттракторе.
    Attractor(u32),
    /// Абсолютный фокус на конкретном кристалле.
    Crystal(u32),
}

impl DroneCombatMode {
    pub(crate) fn allows_drone_hit(self) -> bool {
        matches!(self, Self::Garrison | Self::PointReady)
    }

    /// Проверяет, разрешён ли ближний удар по статичной цели `target_ref` в текущем режиме отряда.
    pub(crate) fn allows_static_hit(self, target_ref: StaticTargetRef) -> bool {
        match self {
            Self::PointReady => true,
            Self::Entity(ts) => {
                matches!(target_ref, StaticTargetRef::Building(b) if b.owner_id == ts.owner_id)
            }
            Self::Attractor(id) => {
                matches!(target_ref, StaticTargetRef::Attractor(a) if a == id)
            }
            Self::Crystal(id) => {
                matches!(target_ref, StaticTargetRef::Crystal(c) if c == id)
            }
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
        Some(SquadTarget::Entity {
            target_player_id,
            slot,
            ..
        }) => DroneCombatMode::Entity(TargetSlot {
            owner_id: target_player_id,
            slot,
        }),
        Some(SquadTarget::Attractor { attractor_id, .. }) => {
            DroneCombatMode::Attractor(attractor_id)
        }
        Some(SquadTarget::Crystal { crystal_id, .. }) => DroneCombatMode::Crystal(crystal_id),
        Some(SquadTarget::Point { x, y }) => {
            if (x - drone.x).hypot(y - drone.y) <= balance.drones.manual_arrive_radius {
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
    let (dx, dy) = grid::axial_to_pixel(destroyed_slot.coord(), hex_size);
    let mut best_slot: Option<SlotId> = None;
    let mut best_score = f32::INFINITY;

    for (&slot, b) in target_base.grid.buildings() {
        if b.hp <= 0.0 || slot == destroyed_slot {
            continue;
        }
        let (cx, cy) = grid::axial_to_pixel(slot.coord(), hex_size);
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

/// Выбирает цель для Турели по приоритетам:
/// 1. Ручной фокус (с подстановкой преграждающего модуля на луче LoS).
/// 2. Срочная самооборона (`<= 65` px от края зоны или самой турели).
/// 3. Ближайший вражеский дрон в `range`.
/// 4. Ближайшее вражеское здание без щита в `range + radius` (с проверкой LoS).
/// 5. Ближайшая активная нейтральная цель (`owner_id == None`) в `range + radius`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn pick_turret_target(
    owner_base: &PlayerBase,
    turret_x: f32,
    turret_y: f32,
    range: f32,
    bases: &BTreeMap<u32, PlayerBase>,
    drones: &[Drone],
    static_targets: &[StaticTarget],
    balance: &BalanceConfig,
) -> Option<CombatTarget> {
    let owner_id = owner_base.id;

    if let Some(focus) = owner_base.combat.manual_focus
        && let Some(idx) = resolve_focused_static(
            owner_id,
            focus,
            turret_x,
            turret_y,
            range,
            bases,
            static_targets,
            balance,
        )
    {
        return Some(CombatTarget::StaticIndex(idx));
    }

    let zr = arena::zone_radius(owner_base.grid.hq_level(), balance);
    let urgent_zone_r = zr + balance.combat.urgent_defense_range;
    let urgent_turret_r = balance.combat.urgent_defense_range;
    let mut best_urgent: Option<(usize, f32)> = None;
    let mut best_any: Option<(usize, f32)> = None;

    for (idx, d) in drones.iter().enumerate() {
        if d.owner_id == owner_id || d.hp <= 0.0 {
            continue;
        }
        let dist_turret = (d.x - turret_x).hypot(d.y - turret_y);
        if dist_turret > range {
            continue;
        }
        if best_any.is_none_or(|(_, best_d)| dist_turret < best_d) {
            best_any = Some((idx, dist_turret));
        }
        let dist_zone = (d.x - owner_base.x).hypot(d.y - owner_base.y);
        if (dist_turret <= urgent_turret_r || dist_zone <= urgent_zone_r)
            && best_urgent.is_none_or(|(_, best_d)| dist_turret < best_d)
        {
            best_urgent = Some((idx, dist_turret));
        }
    }
    if let Some((idx, _)) = best_urgent.or(best_any) {
        return Some(CombatTarget::DroneIndex(idx));
    }

    pick_nearest_enemy_building(owner_id, turret_x, turret_y, range, bases, static_targets, balance)
        .or_else(|| find_nearest_neutral_static(turret_x, turret_y, range, static_targets))
        .map(CombatTarget::StaticIndex)
}

/// Выбирает цель для дрона-Стрелка (`hitscan`) строго по режиму `mode`.
pub(crate) fn pick_shooter_target(
    drone: &Drone,
    mode: DroneCombatMode,
    bases: &BTreeMap<u32, PlayerBase>,
    drones: &[Drone],
    static_targets: &[StaticTarget],
    balance: &BalanceConfig,
) -> Option<CombatTarget> {
    let range = balance.drones.spec(DroneKind::Shooter).range;

    match mode {
        DroneCombatMode::Entity(focus) => resolve_focused_static(
            drone.owner_id,
            focus,
            drone.x,
            drone.y,
            range,
            bases,
            static_targets,
            balance,
        )
        .map(CombatTarget::StaticIndex),
        DroneCombatMode::Attractor(id) => find_specific_static(
            StaticTargetRef::Attractor(id),
            drone.x,
            drone.y,
            range,
            static_targets,
        )
        .map(CombatTarget::StaticIndex),
        DroneCombatMode::Crystal(id) => find_specific_static(
            StaticTargetRef::Crystal(id),
            drone.x,
            drone.y,
            range,
            static_targets,
        )
        .map(CombatTarget::StaticIndex),
        DroneCombatMode::Garrison => {
            find_nearest_enemy_drone(drone.owner_id, drone.x, drone.y, range, drones)
                .map(CombatTarget::DroneIndex)
                .or_else(|| {
                    find_nearest_crystal_static(drone.x, drone.y, range, static_targets)
                        .map(CombatTarget::StaticIndex)
                })
        }
        DroneCombatMode::PointReady => {
            if let Some(idx) =
                find_nearest_enemy_drone(drone.owner_id, drone.x, drone.y, range, drones)
            {
                return Some(CombatTarget::DroneIndex(idx));
            }
            pick_nearest_enemy_building(
                drone.owner_id,
                drone.x,
                drone.y,
                range,
                bases,
                static_targets,
                balance,
            )
            .or_else(|| find_nearest_neutral_static(drone.x, drone.y, range, static_targets))
            .map(CombatTarget::StaticIndex)
        }
        DroneCombatMode::PointTransit => None,
    }
}

fn pick_nearest_enemy_building(
    owner_id: u32,
    from_x: f32,
    from_y: f32,
    range: f32,
    bases: &BTreeMap<u32, PlayerBase>,
    static_targets: &[StaticTarget],
    balance: &BalanceConfig,
) -> Option<usize> {
    let mut best: Option<(TargetSlot, f32)> = None;
    for target in static_targets {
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
) -> Option<usize> {
    let mut best: Option<(usize, f32)> = None;
    for (idx, target) in static_targets.iter().enumerate() {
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

fn find_nearest_crystal_static(
    from_x: f32,
    from_y: f32,
    range: f32,
    static_targets: &[StaticTarget],
) -> Option<usize> {
    let mut best: Option<(usize, f32)> = None;
    for (idx, target) in static_targets.iter().enumerate() {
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
    bases: &BTreeMap<u32, PlayerBase>,
    drones: &[Drone],
    attractors: &[Attractor],
    crystals: &[Crystal],
    balance: &BalanceConfig,
) -> Option<PointZoneGoal> {
    // Оставляем запас `20` px от границы `manual_arrive_radius`, чтобы ближник у крайней цели
    // не вылетал обратно в `PointTransit`.
    let leash_r = (zone_r - 20.0).max(40.0);

    // 1. Вражеские дроны в зоне точки.
    let mut best_drone: Option<(PointZoneGoal, f32)> = None;
    for d in drones {
        if d.owner_id == owner_id || d.hp <= 0.0 {
            continue;
        }
        if (d.x - point_x).hypot(d.y - point_y) > leash_r {
            continue;
        }
        let dist = (d.x - drone_x).hypot(d.y - drone_y);
        if best_drone.is_none_or(|(_, bd)| dist < bd) {
            best_drone = Some((
                PointZoneGoal {
                    x: d.x,
                    y: d.y,
                    radius: balance.drones.spec(d.kind).radius,
                    building: None,
                },
                dist,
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
    for c in crystals {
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

/// Находит индекс ближайшего живого вражеского дрона в радиусе `max_range`.
pub(crate) fn find_nearest_enemy_drone(
    owner_id: u32,
    x: f32,
    y: f32,
    max_range: f32,
    drones: &[Drone],
) -> Option<usize> {
    let mut best: Option<(usize, f32)> = None;
    for (idx, d) in drones.iter().enumerate() {
        if d.owner_id == owner_id || d.hp <= 0.0 {
            continue;
        }
        let dist = (d.x - x).hypot(d.y - y);
        if dist <= max_range && best.is_none_or(|(_, bd)| dist < bd) {
            best = Some((idx, dist));
        }
    }
    best.map(|(idx, _)| idx)
}
