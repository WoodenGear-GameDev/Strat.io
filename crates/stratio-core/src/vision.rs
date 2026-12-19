//! Единая система обзора, тумана войны и деградации скрытых целей (`docs/network_and_meta.md` §3).
//! Используется одинаково сервером (`stratio-game`), симулятором (`stratio-sim`),
//! восприятием PvP-ботов (`ai/pvp_bot/perception.rs`), телепортом (`movement/teleport.rs`) и `stratio-wasm`.

use crate::arena;
use crate::building::BaseGrid;
use crate::config::BalanceConfig;
use crate::grid;
use crate::types::BuildingKind;
use crate::world::{Drone, PlayerBase, SquadOrder, SquadTarget, WorldState};

/// Один круг обзора игрока (Ядро с бонусом Турелей, Узел или живой дрон).
#[derive(Clone, Copy)]
pub struct VisionArea {
    pub x: f32,
    pub y: f32,
    pub radius: f32,
}

/// Глобальный маркер Топ-3 лидера (передаётся поверх тумана войны).
#[derive(Clone, Copy)]
pub struct TopLeaderPoint {
    pub player_id: u32,
    pub x: f32,
    pub y: f32,
    pub color_id: u8,
    pub rank: u8,
}

/// Глобальный маркер высокотирового дрона во внутреннем кольце (`intruder_ping`).
#[derive(Clone, Copy)]
pub struct IntruderPingPoint {
    pub owner_id: u32,
    pub x: f32,
    pub y: f32,
    pub color_id: u8,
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

/// Собирает Топ-3 лидеров матча среди не-Ульев, набравших `>= minimap_leader_min_score`.
pub fn collect_top_leaders(world: &WorldState, balance: &BalanceConfig) -> Vec<TopLeaderPoint> {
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
        .enumerate()
        .map(|(i, b)| TopLeaderPoint {
            player_id: b.id,
            x: b.x,
            y: b.y,
            color_id: b.color_id,
            rank: (i + 1) as u8,
        })
        .collect()
}

/// Собирает маркеры `intruder_ping` для высокотировых дронов во внутренних кольцах (единая формула).
pub fn collect_intruder_pings(
    world: &WorldState,
    balance: &BalanceConfig,
) -> Vec<IntruderPingPoint> {
    let mut pings = Vec::new();
    for d in &world.drones.items {
        let Some(owner) = world.bases.get(&d.owner_id) else {
            continue;
        };
        // Системный Улей живёт в Кольце 1 с Ядром Lv2 и не считается нарушителем кольца.
        if owner.is_hive() || owner.combat.shield.is_ring_pressure_immune() {
            continue;
        }
        let ring = arena::ring_of_point(d.x, d.y, balance);
        if owner.grid.hq_level() > ring {
            pings.push(IntruderPingPoint {
                owner_id: d.owner_id,
                x: d.x,
                y: d.y,
                color_id: owner.color_id,
            });
        }
    }
    pings
}

/// Деградирует `SquadTarget::Entity` в `SquadTarget::Point(last_x, last_y)`, если целевой враг
/// исчез или ушёл в туман войны (системные базы Улья видят весь мир и пропускаются).
/// Вызывается из `tick.rs`, чтобы `stratio-game` и `stratio-sim` работали идентично.
pub(crate) fn degrade_hidden_squad_targets(world: &mut WorldState, balance: &BalanceConfig) {
    let pad = balance.world.server_fog_pad;
    let hex_size = balance.world.hex_size;
    let mut updates: Vec<(u32, SquadOrder)> = Vec::new();

    for (&player_id, base) in &world.bases {
        match base.squad.order {
            SquadOrder::Active {
                target:
                    SquadTarget::Attractor {
                        attractor_id,
                        last_x,
                        last_y,
                    },
                had_drones,
            } => {
                if !world
                    .attractors
                    .items
                    .iter()
                    .any(|a| a.id == attractor_id && a.hp > 0.0)
                {
                    updates.push((
                        player_id,
                        SquadOrder::Active {
                            target: SquadTarget::Point {
                                x: last_x,
                                y: last_y,
                            },
                            had_drones,
                        },
                    ));
                }
            }
            SquadOrder::Active {
                target:
                    SquadTarget::Crystal {
                        crystal_id,
                        last_x,
                        last_y,
                    },
                had_drones,
            } => {
                let visible = world
                    .crystals
                    .items
                    .iter()
                    .find(|c| c.id == crystal_id && c.hp > 0.0)
                    .is_some_and(|c| {
                        if base.is_hive() {
                            return true;
                        }
                        let vision = collect_player_vision(
                            player_id,
                            base.x,
                            base.y,
                            &base.grid,
                            &world.drones.items,
                            balance,
                        );
                        is_circle_visible(c.x, c.y, c.radius + pad, &vision)
                    });
                if !visible {
                    updates.push((
                        player_id,
                        SquadOrder::Active {
                            target: SquadTarget::Point {
                                x: last_x,
                                y: last_y,
                            },
                            had_drones,
                        },
                    ));
                }
            }
            SquadOrder::Active {
                target:
                    SquadTarget::Entity {
                        target_player_id,
                        slot,
                        last_x,
                        last_y,
                    },
                had_drones,
            } if !base.is_hive() => {
                // Ульи видят всю карту (`docs/network_and_meta.md` §3) — их рейд-приказы не сбрасываются туманом.
                let new_target = if let Some(target_base) = world.bases.get(&target_player_id)
                    && target_base.grid.has_building(slot)
                {
                    let vision = collect_player_vision(
                        player_id,
                        base.x,
                        base.y,
                        &base.grid,
                        &world.drones.items,
                        balance,
                    );
                    let (tx, ty) = arena::slot_world_pos(target_base.x, target_base.y, slot, hex_size);
                    if is_circle_visible(tx, ty, pad, &vision) {
                        SquadTarget::Entity {
                            target_player_id,
                            slot,
                            last_x: tx,
                            last_y: ty,
                        }
                    } else {
                        SquadTarget::Point {
                            x: last_x,
                            y: last_y,
                        }
                    }
                } else {
                    SquadTarget::Point {
                        x: last_x,
                        y: last_y,
                    }
                };
                updates.push((
                    player_id,
                    SquadOrder::Active {
                        target: new_target,
                        had_drones,
                    },
                ));
            }
            _ => {}
        }
    }

    for (player_id, new_order) in updates {
        if let Some(base) = world.bases.get_mut(&player_id) {
            base.squad.order = new_order;
        }
    }
}
