//! Read-only система обзора и тумана войны (`docs/network_and_meta.md` §3).
//! Используется одинаково сервером (`stratio-game`), симулятором (`stratio-sim`),
//! восприятием PvP-ботов (`ai/pvp_bot/perception.rs`), телепортом (`movement/teleport.rs`),
//! приказами (`orders.rs`) и `stratio-wasm`.

use crate::arena;
use crate::building::BaseGrid;
use crate::config::BalanceConfig;
use crate::grid;
use stratio_types::BuildingKind;
use crate::world::Drone;

/// Один круг обзора игрока (Ядро с бонусом Турелей, Узел или живой дрон).
#[derive(Clone, Copy)]
pub struct VisionArea {
    pub x: f32,
    pub y: f32,
    pub radius: f32,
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

/// Проверяет попадание точки `(x, y)` в круги обзора игрока с допуском `pad`.
pub fn is_point_visible(x: f32, y: f32, vision: &[VisionArea], pad: f32) -> bool {
    is_circle_visible(x, y, pad, vision)
}

/// Проверяет пересечение круга `(x, y, radius)` хотя бы с одним кругом обзора игрока.
pub fn is_circle_visible(x: f32, y: f32, radius: f32, vision: &[VisionArea]) -> bool {
    vision
        .iter()
        .any(|v| (x - v.x).hypot(y - v.y) <= v.radius + radius)
}
