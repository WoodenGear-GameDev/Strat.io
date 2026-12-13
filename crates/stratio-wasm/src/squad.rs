//! Клиентское состояние отряда дронов, выделенной Казармы, кругов обзора и оффлайн-симуляции.
//! Опирается на docs/client_and_controls.md §3–§4 (4 тактические кнопки, `R_dock`, `allowVisionClamp`).

use stratio_core::BalanceConfig;
use stratio_core::building::{self, BaseGrid, BuildingKind, SlotId};
use stratio_core::drone::{self, BaseSteeringInfo, Drone, DroneKind, DroneRole, SquadTarget};
use stratio_core::economy::EconomyState;
use stratio_core::grid;
use stratio_protocol::NetDroneRole;

use crate::camera::{Camera, CameraContext, VisionCircle};
use crate::net::NetClient;

/// Хранит клиентское состояние отряда, оффлайн-дронов и выделенной Казармы.
pub struct SquadState {
    /// Локальные дроны оффлайн-песочницы (в онлайне дроны приходят в `NetClient::drones`).
    pub local_drones: Vec<Drone>,
    local_next_drone_id: u32,
    /// Тумблер «Автоподкрепление» (синхронизируется с сервером в `Snapshot`).
    pub auto_reinforce: bool,
    /// Единственная цель отряда (`None` или `Point`).
    pub target: SquadTarget,
    /// Выделенная своя Казарма (для паузы и переключения типа дрона).
    pub selected_barracks: Option<SlotId>,
}

impl SquadState {
    /// Создаёт пустое начальное состояние отряда.
    pub fn new() -> Self {
        Self {
            local_drones: Vec::new(),
            local_next_drone_id: 1,
            auto_reinforce: false,
            target: SquadTarget::None,
            selected_barracks: None,
        }
    }

    /// Продвигает спавн Казарм и руление локальных дронов на шаг `dt` в оффлайн-песочнице.
    pub fn step_offline(
        &mut self,
        base_origin: (f32, f32),
        base: &mut BaseGrid,
        economy: &mut EconomyState,
        camera: &mut Camera,
        dt: f32,
        balance: &BalanceConfig,
    ) {
        drone::step_barracks_spawns(
            1,
            base_origin.0,
            base_origin.1,
            base,
            economy,
            self.auto_reinforce,
            self.target,
            &mut self.local_drones,
            &mut self.local_next_drone_id,
            dt,
            balance,
        );
        let welzl = grid::open_hexes_enclosing_circle(base.open_hexes(), balance.world.hex_size);
        let base_info = [BaseSteeringInfo {
            owner_id: 1,
            x: base_origin.0,
            y: base_origin.1,
            welzl_r: welzl.radius,
            hq_level: base.hq_level(),
            squad_target: self.target,
        }];
        drone::step_drones(&mut self.local_drones, &base_info, dt, balance);

        if !self.auto_reinforce && !matches!(self.target, SquadTarget::None) {
            let has_squad = self.local_drones.iter().any(|d| d.role == DroneRole::Squad);
            if !has_squad {
                self.target = SquadTarget::None;
                if camera.context() == CameraContext::Drones {
                    camera.set_context(CameraContext::Base);
                }
            }
        }
    }

    /// Отдаёт приказ отряду лететь в точку `(x, y)` и переводит камеру в контекст `Дроны`.
    pub fn issue_order(&mut self, x: f32, y: f32, net: &mut NetClient, camera: &mut Camera) {
        self.target = SquadTarget::Point { x, y };
        for d in &mut self.local_drones {
            d.role = DroneRole::Squad;
            d.en_route_manual = true;
        }
        net.send_squad_order_point(x, y);
        camera.set_context(CameraContext::Drones);
        camera.focus_point(x, y);
    }

    /// Переключает тумблер «Автоподкрепление» и уведомляет сервер.
    pub fn toggle_auto_reinforce(&mut self, net: &mut NetClient) {
        self.auto_reinforce = !self.auto_reinforce;
        net.send_auto_reinforce(self.auto_reinforce);
    }

    /// Сбрасывает `target`, возвращает дронов в гарнизон и переводит камеру в `Базу`.
    /// Тумблер `auto_reinforce` при этом НЕ выключается.
    pub fn recall_home(&mut self, net: &mut NetClient, camera: &mut Camera) {
        self.target = SquadTarget::None;
        for d in &mut self.local_drones {
            d.role = DroneRole::Garrison;
            d.en_route_manual = false;
        }
        net.send_recall_home();
        camera.reset_to_base();
    }

    /// Выделяет свою Казарму в мировой точке `(world_x, world_y)` или снимает выделение.
    pub fn try_select_barracks_at(
        &mut self,
        world_x: f32,
        world_y: f32,
        base_origin: (f32, f32),
        base: &BaseGrid,
        balance: &BalanceConfig,
    ) {
        let local_x = world_x - base_origin.0;
        let local_y = world_y - base_origin.1;
        let coord = grid::pixel_to_axial(local_x, local_y, balance.world.hex_size);
        let slot = SlotId::Full(coord);
        if base
            .buildings()
            .get(&slot)
            .is_some_and(|b| b.kind == BuildingKind::Barracks)
        {
            self.selected_barracks = Some(slot);
        } else {
            self.selected_barracks = None;
        }
    }

    /// Переключает паузу выделенной Казармы и ставит пакет `SetBarracksMode` в очередь сети.
    pub fn toggle_selected_barracks_pause(
        &self,
        base: &mut BaseGrid,
        net: &mut NetClient,
        balance: &BalanceConfig,
    ) -> bool {
        let Some(slot) = self.selected_barracks else {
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

    /// Переключает тип дрона выделенной Казармы по кругу среди доступных её уровню.
    pub fn cycle_selected_barracks_drone(
        &self,
        base: &mut BaseGrid,
        net: &mut NetClient,
        balance: &BalanceConfig,
    ) -> bool {
        let Some(slot) = self.selected_barracks else {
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

    /// Проверяет, лежит ли мировая точка `(world_x, world_y)` внутри радиуса докинга `R_dock`.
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

    /// Собирает круги обзора игрока (`allowVisionClamp`): своя база + живые свои дроны + цель.
    pub fn vision_circles(
        &self,
        base_origin: (f32, f32),
        base_vision_radius: f32,
        net: &NetClient,
        balance: &BalanceConfig,
    ) -> Vec<VisionCircle> {
        let mut circles = vec![VisionCircle {
            x: base_origin.0,
            y: base_origin.1,
            radius: base_vision_radius,
        }];
        let unit_r = balance.drones.unit_vision_radius;
        if let SquadTarget::Point { x, y } = self.target {
            circles.push(VisionCircle {
                x,
                y,
                radius: unit_r,
            });
        }
        if net.is_online() {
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
        } else {
            for d in &self.local_drones {
                circles.push(VisionCircle {
                    x: d.x,
                    y: d.y,
                    radius: unit_r,
                });
            }
        }
        circles
    }

    /// Считает количество своих дронов в отряде и в гарнизоне (`(squad, garrison)`).
    pub fn count_my_drones(&self, net: &NetClient) -> (u32, u32) {
        let mut squad = 0;
        let mut garrison = 0;
        if net.is_online() {
            let my_id = net.my_player_id();
            for d in net.drones() {
                if Some(d.owner_id) == my_id {
                    match d.role {
                        NetDroneRole::Squad => squad += 1,
                        NetDroneRole::Garrison => garrison += 1,
                    }
                }
            }
        } else {
            for d in &self.local_drones {
                match d.role {
                    DroneRole::Squad => squad += 1,
                    DroneRole::Garrison => garrison += 1,
                }
            }
        }
        (squad, garrison)
    }
}
