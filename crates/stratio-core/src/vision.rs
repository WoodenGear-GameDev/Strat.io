//! Read-only система обзора и тумана войны (`docs/network_and_meta.md` §3).
//! Используется одинаково сервером (`stratio-game`), симулятором (`stratio-sim`),
//! восприятием PvP-ботов (`ai/pvp_bot/perception.rs`), телепортом (`movement/teleport.rs`),
//! приказами (`orders.rs`) и `stratio-wasm`.

use crate::arena;
use crate::building::BaseGrid;
use crate::config::BalanceConfig;
use crate::grid;
use crate::spatial::{QueryStamp, SpatialGrid};
use stratio_types::BuildingKind;
use crate::world::{Attractor, Drone, WorldState};

/// Анти-попинг запас серверного тумана войны (в мировых пикселях) поверх кругов обзора.
pub const SERVER_FOG_PAD: f32 = 36.0;

/// Один круг обзора игрока (Ядро с бонусом Турелей, Узел, живой дрон или активный маяк).
#[derive(Clone, Copy)]
pub struct VisionArea {
    pub x: f32,
    pub y: f32,
    pub radius: f32,
}

/// Единый результат расчёта видимого мира для игрока или PvP-бота (только индексы/ID, без сетевых DTO).
pub struct VisibleWorld {
    pub vision: Vec<VisionArea>,
    /// Длина префикса `vision`, относящегося только к собственной базе и дронам игрока (без обзора маяков).
    pub player_vision_len: usize,
    pub base_ids: Vec<u32>,
    pub drone_indices: Vec<usize>,
    pub crystal_indices: Vec<usize>,
}

/// Собирает круги обзора только от зданий базы (`Ядро + бонус Турелей` и `Узлы`).
/// Не требует `&[Drone]`, поэтому напрямую вызывается из `stratio-wasm` (убирает дубль в `tactics.rs`).
pub fn collect_base_vision(
    base_x: f32,
    base_y: f32,
    grid_data: &BaseGrid,
    balance: &BalanceConfig,
) -> Vec<VisionArea> {
    let w = &balance.world;
    let turret_count = grid_data.count_kind(BuildingKind::Turret) as f32;
    let turret_bonus = (turret_count * w.turret_vision_per_turret).min(w.turret_vision_cap);
    let base_r = arena::zone_radius(grid_data.hq_level(), balance) + w.base_vision_extra + turret_bonus;

    let mut areas = vec![VisionArea {
        x: base_x,
        y: base_y,
        radius: base_r,
    }];

    let node_vision_r = arena::node_disk_radius(balance) + w.node_vision_extra;
    for (&slot, b) in grid_data.buildings() {
        if b.kind == BuildingKind::Node {
            let (cx, cy) = grid::axial_to_pixel(slot.coord(), w.hex_size);
            areas.push(VisionArea {
                x: base_x + cx,
                y: base_y + cy,
                radius: node_vision_r,
            });
        }
    }
    areas
}

/// Собирает полный список кругов обзора одного игрока (`база + Узлы + живые дроны`).
pub fn collect_player_vision(
    owner_id: u32,
    base_x: f32,
    base_y: f32,
    grid_data: &BaseGrid,
    drones: &[Drone],
    balance: &BalanceConfig,
) -> Vec<VisionArea> {
    let mut areas = collect_base_vision(base_x, base_y, grid_data, balance);
    let unit_r = balance.drones.unit_vision_radius;
    for d in drones {
        if d.owner_id == owner_id {
            areas.push(VisionArea {
                x: d.x,
                y: d.y,
                radius: unit_r,
            });
        }
    }
    areas
}

/// Добавляет круги подсветки всех активных маяков-Аттракторов поверх тумана войны.
pub fn append_attractor_vision(
    areas: &mut Vec<VisionArea>,
    attractors: &[Attractor],
    balance: &BalanceConfig,
) {
    let beacon_r = balance.pve.attractor.vision_radius;
    for a in attractors {
        if a.is_active() {
            areas.push(VisionArea {
                x: a.x,
                y: a.y,
                radius: beacon_r,
            });
        }
    }
}

/// Единый сбор видимых баз, дронов и кристаллов для игрока или PvP-бота поверх готовых `SpatialGrid`.
/// Возвращает `None`, если база `viewer_id` отсутствует в `world.bases`.
pub fn collect_visible_world(
    viewer_id: u32,
    world: &WorldState,
    drone_grid: &SpatialGrid<usize>,
    crystal_grid: &SpatialGrid<usize>,
    stamp: &mut QueryStamp,
    balance: &BalanceConfig,
) -> Option<VisibleWorld> {
    let my_base = world.bases.get(&viewer_id)?;
    let pad = SERVER_FOG_PAD;

    let mut vision = collect_player_vision(
        viewer_id,
        my_base.x,
        my_base.y,
        &my_base.grid,
        &world.drones.items,
        balance,
    );
    let player_vision_len = vision.len();
    append_attractor_vision(&mut vision, &world.attractors.items, balance);

    // 1. Базы: своя всегда видна; чужая — по кругу Вельцля с допуском `server_fog_pad`.
    let mut base_ids = Vec::new();
    for (&other_id, base) in &world.bases {
        let is_own = other_id == viewer_id;
        let welzl = base.grid.welzl();
        if is_own
            || is_circle_visible(
                base.x + welzl.x,
                base.y + welzl.y,
                welzl.radius + pad,
                &vision,
            )
        {
            base_ids.push(other_id);
        }
    }

    // 2. Дроны: дедупликация кандидатов через одно поколение `stamp` по всем кругам обзора (без `sort`/`dedup`).
    let mut drone_candidates = Vec::new();
    let drone_gen = stamp.next_gen();
    for v in &vision {
        drone_grid.extend_circle_stamped(v.x, v.y, v.radius + pad, stamp, drone_gen, &mut drone_candidates);
    }

    let mut drone_indices = Vec::with_capacity(drone_candidates.len());
    for idx in drone_candidates {
        let d = &world.drones.items[idx];
        if d.owner_id == viewer_id || is_circle_visible(d.x, d.y, pad, &vision) {
            drone_indices.push(idx);
        }
    }

    // 3. Живые кристаллы: дедупликация кандидатов через `stamp` по всем кругам обзора.
    let mut crystal_candidates = Vec::new();
    let crystal_gen = stamp.next_gen();
    for v in &vision {
        crystal_grid.extend_circle_stamped(
            v.x,
            v.y,
            v.radius + pad,
            stamp,
            crystal_gen,
            &mut crystal_candidates,
        );
    }

    let mut crystal_indices = Vec::with_capacity(crystal_candidates.len());
    for idx in crystal_candidates {
        let c = &world.crystals.items[idx];
        if c.hp > 0.0 && is_circle_visible(c.x, c.y, c.radius + pad, &vision) {
            crystal_indices.push(idx);
        }
    }

    Some(VisibleWorld {
        vision,
        player_vision_len,
        base_ids,
        drone_indices,
        crystal_indices,
    })
}

/// Проверяет попадание точки `(x, y)` в круги обзора игрока с допуском `pad`.
pub fn is_point_visible(x: f32, y: f32, vision: &[VisionArea], pad: f32) -> bool {
    is_circle_visible(x, y, pad, vision)
}

/// Проверяет пересечение круга `(x, y, radius)` хотя бы с одним кругом обзора игрока.
pub fn is_circle_visible(x: f32, y: f32, radius: f32, vision: &[VisionArea]) -> bool {
    vision.iter().any(|v| {
        let r = v.radius + radius;
        let dx = x - v.x;
        let dy = y - v.y;
        dx * dx + dy * dy <= r * r
    })
}
