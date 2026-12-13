//! Клиентское состояние отряда, выделения Казармы/Турели, кругов обзора и выбора врага.
//! Работает строго поверх серверных данных `NetClient` (без оффлайн-песочницы).

use stratio_core::BalanceConfig;
use stratio_core::building::{self, BaseGrid, BuildingKind, SlotId};
use stratio_core::drone::{self, DroneKind, SquadTarget};
use stratio_core::grid;
use stratio_core::movement::{self, BaseDisk, VisionArea};
use stratio_protocol::NetDroneRole;

use crate::camera::{Camera, CameraContext, VisionCircle};
use crate::net::{self, NetClient};

/// Хранит клиентское состояние отряда и выделенного модуля (Казармы или Турели).
pub struct SquadState {
    pub auto_reinforce: bool,
    pub target: SquadTarget,
    /// Выделенный свой модуль (Казарма или Турель) для нижней мини-панели режимов.
    pub selected_building: Option<SlotId>,
}

impl SquadState {
    pub fn new() -> Self {
        Self {
            auto_reinforce: false,
            target: SquadTarget::None,
            selected_building: None,
        }
    }

    /// Отправляет приказ отряду лететь в точку `(x, y)` (или атаковать вражеский модуль).
    #[allow(clippy::too_many_arguments)]
    pub fn issue_order(
        &mut self,
        x: f32,
        y: f32,
        base_origin: (f32, f32),
        base: &BaseGrid,
        net: &mut NetClient,
        camera: &mut Camera,
        balance: &BalanceConfig,
    ) {
        if let Some((enemy_id, slot)) = find_enemy_building_at(x, y, net, balance) {
            self.target = SquadTarget::Point { x, y };
            net.send_squad_order_entity(enemy_id, slot);
        } else {
            self.target = SquadTarget::Point { x, y };
            net.send_squad_order_point(x, y);
        }
        let circles = self.vision_circles(base_origin, base, net, balance);
        camera.set_context(CameraContext::Drones);
        camera.focus_point(x, y, &circles);
    }

    pub fn toggle_auto_reinforce(&mut self, net: &mut NetClient) {
        self.auto_reinforce = !self.auto_reinforce;
        net.send_auto_reinforce(self.auto_reinforce);
    }

    pub fn recall_home(&mut self, net: &mut NetClient, camera: &mut Camera) {
        self.target = SquadTarget::None;
        net.send_recall_home();
        camera.reset_to_base();
    }

    /// Выделяет любой свой живой модуль в точке `(world_x, world_y)` (целый гекс или ромб-Генератор)
    /// либо снимает выделение. Возвращает `true`, если выделение изменилось.
    pub fn try_select_module_at(
        &mut self,
        world_x: f32,
        world_y: f32,
        base_origin: (f32, f32),
        base: &BaseGrid,
        balance: &BalanceConfig,
    ) -> bool {
        let local_x = world_x - base_origin.0;
        let local_y = world_y - base_origin.1;
        let coord = grid::pixel_to_axial(local_x, local_y, balance.world.hex_size);
        let full_slot = SlotId::Full(coord);
        let next_selected = if base.buildings().contains_key(&full_slot) {
            Some(full_slot)
        } else {
            let rhombus = grid::nearest_rhombus(local_x, local_y, coord, balance.world.hex_size);
            let rh_slot = SlotId::Rhombus(coord, rhombus);
            if base.buildings().contains_key(&rh_slot) {
                Some(rh_slot)
            } else {
                None
            }
        };
        let changed = self.selected_building != next_selected;
        self.selected_building = next_selected;
        changed
    }

    pub fn toggle_selected_barracks_pause(
        &self,
        base: &mut BaseGrid,
        net: &mut NetClient,
        balance: &BalanceConfig,
    ) -> bool {
        let Some(slot) = self.selected_building else {
            return false;
        };
        let Some(b) = base.buildings().get(&slot) else {
            return false;
        };
        if b.kind != BuildingKind::Barracks {
            return false;
        }
        let next_paused = !b.barracks_paused;
        let kind = b.barracks_drone;
        if building::set_barracks_mode(base, slot, next_paused, kind, balance) {
            net.queue_barracks_mode(slot, next_paused, kind);
            true
        } else {
            false
        }
    }

    pub fn cycle_selected_barracks_drone(
        &self,
        base: &mut BaseGrid,
        net: &mut NetClient,
        balance: &BalanceConfig,
    ) -> bool {
        let Some(slot) = self.selected_building else {
            return false;
        };
        let Some(b) = base.buildings().get(&slot) else {
            return false;
        };
        if b.kind != BuildingKind::Barracks {
            return false;
        }
        let paused = b.barracks_paused;
        let max_code = b.level.min(3) - 1;
        let next_code = (b.barracks_drone.to_u8() + 1) % (max_code + 1);
        let next_kind = DroneKind::from_u8(next_code).unwrap_or(DroneKind::Raider);
        if building::set_barracks_mode(base, slot, paused, next_kind, balance) {
            net.queue_barracks_mode(slot, paused, next_kind);
            true
        } else {
            false
        }
    }

    /// Переключает режим выделенной Турели (`0` Автопушка, `1` Плазма Lv2+, `2` Осадная Lv3).
    pub fn set_selected_turret_mode(
        &self,
        mode: u8,
        base: &mut BaseGrid,
        net: &mut NetClient,
        balance: &BalanceConfig,
    ) -> bool {
        let Some(slot) = self.selected_building else {
            return false;
        };
        if building::set_turret_mode(base, slot, mode, balance) {
            net.queue_turret_mode(slot, mode);
            true
        } else {
            false
        }
    }

    pub fn is_inside_dock(
        world_x: f32,
        world_y: f32,
        base_origin: (f32, f32),
        base: &BaseGrid,
        balance: &BalanceConfig,
    ) -> bool {
        let welzl = grid::open_hexes_enclosing_circle(base.open_hexes(), balance.world.hex_size);
        let r_dock = drone::dock_radius(welzl.radius, balance);
        (world_x - base_origin.0).hypot(world_y - base_origin.1) <= r_dock
    }

    /// Собирает все круги обзора игрока (Ядро + бонус Турелей, Узлы, живые свои дроны).
    pub fn vision_circles(
        &self,
        base_origin: (f32, f32),
        base: &BaseGrid,
        net: &NetClient,
        balance: &BalanceConfig,
    ) -> Vec<VisionCircle> {
        let w = &balance.world;
        let turret_bonus =
            (base.count_kind(BuildingKind::Turret) as f32 * w.turret_vision_per_turret)
                .min(w.turret_vision_cap);
        let base_r =
            movement::zone_radius(base.hq_level(), balance) + w.base_vision_extra + turret_bonus;

        let mut circles = vec![VisionCircle {
            x: base_origin.0,
            y: base_origin.1,
            radius: base_r,
        }];

        let node_r =
            (balance.buildings.node_hex_radius as f32 + 0.5) * w.hex_size + w.node_vision_extra;
        for (&slot, b) in base.buildings() {
            if b.kind == BuildingKind::Node {
                let (cx, cy) = grid::axial_to_pixel(slot.coord(), w.hex_size);
                circles.push(VisionCircle {
                    x: base_origin.0 + cx,
                    y: base_origin.1 + cy,
                    radius: node_r,
                });
            }
        }

        let unit_r = balance.drones.unit_vision_radius;
        let my_id = net.my_player_id();
        for d in net.drones() {
            if Some(d.owner_id) == my_id {
                circles.push(VisionCircle {
                    x: d.x,
                    y: d.y,
                    radius: unit_r,
                });
            }
        }
        circles
    }

    /// Проверяет, допустим ли Гиперпрыжок в `(to_x, to_y)` на клиенте (для зелёного/красного превью).
    pub fn can_teleport_preview(
        &self,
        to_x: f32,
        to_y: f32,
        base_origin: (f32, f32),
        base: &BaseGrid,
        energy: f32,
        net: &NetClient,
        balance: &BalanceConfig,
    ) -> bool {
        let cost =
            movement::teleport_cost(base, base_origin.0, base_origin.1, to_x, to_y, balance);
        if energy < cost {
            return false;
        }
        let vision: Vec<VisionArea> = self
            .vision_circles(base_origin, base, net, balance)
            .into_iter()
            .map(|c| VisionArea {
                x: c.x,
                y: c.y,
                radius: c.radius,
            })
            .collect();

        let mut other_disks: Vec<BaseDisk> = Vec::new();
        let node_r = (balance.buildings.node_hex_radius as f32 + 0.5) * balance.world.hex_size;
        for other in net.other_bases() {
            other_disks.push(BaseDisk {
                owner_id: other.player_id,
                x: other.x,
                y: other.y,
                radius: other.zone_radius,
                is_node: false,
            });
            for b in &other.buildings {
                if net::decode_kind(b.kind) == BuildingKind::Node
                    && let Some(slot) = net::decode_slot(b.slot)
                {
                    let (cx, cy) = grid::axial_to_pixel(slot.coord(), balance.world.hex_size);
                    other_disks.push(BaseDisk {
                        owner_id: other.player_id,
                        x: other.x + cx,
                        y: other.y + cy,
                        radius: node_r,
                        is_node: true,
                    });
                }
            }
        }

        let my_id = net.my_player_id().unwrap_or(0);
        movement::can_teleport_to(my_id, base, to_x, to_y, &vision, &other_disks, balance)
    }

    pub fn count_my_drones(&self, net: &NetClient) -> (u32, u32) {
        let mut squad = 0;
        let mut garrison = 0;
        let my_id = net.my_player_id();
        for d in net.drones() {
            if Some(d.owner_id) == my_id {
                match d.role {
                    NetDroneRole::Squad => squad += 1,
                    NetDroneRole::Garrison => garrison += 1,
                }
            }
        }
        (squad, garrison)
    }
}

/// Ищет видимое вражеское здание в мировой точке `(world_x, world_y)` (для `SetFocus` / `SquadOrderEntity`).
pub fn find_enemy_building_at(
    world_x: f32,
    world_y: f32,
    net: &NetClient,
    balance: &BalanceConfig,
) -> Option<(u32, SlotId)> {
    let hex_size = balance.world.hex_size;
    for other in net.other_bases() {
        for b in &other.buildings {
            let Some(slot) = net::decode_slot(b.slot) else {
                continue;
            };
            let (cx, cy) = grid::axial_to_pixel(slot.coord(), hex_size);
            let r = balance.buildings.spec(net::decode_kind(b.kind)).radius;
            if (other.x + cx - world_x).hypot(other.y + cy - world_y) <= r + 4.0 {
                return Some((other.player_id, slot));
            }
        }
    }
    None
}
