//! Хранилище клиентского состояния (`ClientState`) и тактические хелперы:
//! кэш кругов обзора, превью Гиперпрыжка, выбор модулей базы и приказы отряду.

use stratio_core::BalanceConfig;
use stratio_core::building::{self, BaseGrid, BuildingKind, SlotId, TurretMode};
use stratio_core::drone::{self, DroneKind};
use stratio_core::economy::EconomyState;
use stratio_core::grid;
use stratio_core::movement::{self, BaseDisk, VisionArea};
use stratio_protocol::{ClientMsg, NetDroneRole};

use crate::camera::Camera;
use crate::input::{DoubleTapDetector, GestureTracker, HeldMoveKeys};
use crate::net::{self, NetClient, PendingAction};
use crate::smoothing::VisualSmoother;
use crate::tools::{self, EditTool, InteractionMode};

/// Длительность показа тоста ошибки (`ActionError`) в секундах.
const TOAST_DURATION_SEC: f32 = 2.6;
/// Коэффициент EMA-сглаживания счётчика FPS для отладочной панели `DBG`.
const FPS_EMA_ALPHA: f32 = 0.12;

/// Единое состояние браузерного клиента (общие данные для `lib.rs`, `tactics.rs`, `views.rs`, `hud_view.rs`).
pub struct ClientState {
    pub balance: BalanceConfig,
    pub base: BaseGrid,
    pub base_origin: (f32, f32),
    pub economy: EconomyState,
    pub mode: InteractionMode,
    pub camera: Camera,
    pub net: NetClient,
    pub squad_target: Option<(f32, f32)>,
    pub base_route_target: Option<(f32, f32)>,
    pub auto_reinforce: bool,
    pub last_cursor: Option<(f32, f32)>,
    pub vision_cache: Vec<VisionArea>,
    pub gesture: GestureTracker,
    pub hotkeys: HeldMoveKeys,
    pub double_tap: DoubleTapDetector,
    pub smoother: VisualSmoother,
    pub toast: Option<(String, f32)>,
    pub fps: f32,
}

impl ClientState {
    pub fn new(view_w: f32, view_h: f32) -> Self {
        let balance = BalanceConfig::embedded();
        let base = BaseGrid::new(&balance);
        let economy = EconomyState::new(&balance);
        let net = NetClient::new(&balance);
        let mut s = Self {
            balance,
            base,
            base_origin: (0.0, 0.0),
            economy,
            mode: InteractionMode::neutral(),
            camera: Camera::new(view_w, view_h),
            net,
            squad_target: None,
            base_route_target: None,
            auto_reinforce: false,
            last_cursor: None,
            vision_cache: Vec::new(),
            gesture: GestureTracker::new(),
            hotkeys: HeldMoveKeys::new(),
            double_tap: DoubleTapDetector::new(),
            smoother: VisualSmoother::default(),
            toast: None,
            fps: 60.0,
        };
        rebuild_vision_cache(&mut s);
        s
    }

    pub fn reset_match(&mut self) {
        self.base = BaseGrid::new(&self.balance);
        self.economy = EconomyState::new(&self.balance);
        self.base_origin = (0.0, 0.0);
        self.mode = InteractionMode::neutral();
        self.squad_target = None;
        self.base_route_target = None;
        self.auto_reinforce = false;
        self.smoother.clear();
        self.toast = None;
        self.camera.set_base_origin((0.0, 0.0), true);
        rebuild_vision_cache(self);
    }

    pub fn my_render_origin(&self) -> (f32, f32) {
        self.net
            .my_player_id()
            .map_or(self.base_origin, |id| self.smoother.base_pos(id, self.base_origin))
    }
}

/// Пересчитывает кэш кругов обзора по сглаженным 60 FPS координатам базы, Узлов и своих дронов.
pub fn rebuild_vision_cache(s: &mut ClientState) {
    let w = &s.balance.world;
    let origin = s.my_render_origin();
    let turret_bonus = (s.base.count_kind(BuildingKind::Turret) as f32 * w.turret_vision_per_turret)
        .min(w.turret_vision_cap);
    let base_r =
        movement::zone_radius(s.base.hq_level(), &s.balance) + w.base_vision_extra + turret_bonus;

    s.vision_cache.clear();
    s.vision_cache.push(VisionArea { x: origin.0, y: origin.1, radius: base_r });

    let node_r = (s.balance.buildings.node_hex_radius as f32 + 0.5) * w.hex_size + w.node_vision_extra;
    for (&slot, b) in s.base.buildings() {
        if b.kind == BuildingKind::Node {
            let (cx, cy) = grid::axial_to_pixel(slot.coord(), w.hex_size);
            s.vision_cache.push(VisionArea {
                x: origin.0 + cx,
                y: origin.1 + cy,
                radius: node_r,
            });
        }
    }

    let unit_r = s.balance.drones.unit_vision_radius;
    let my_id = s.net.my_player_id();
    for d in &s.net.data.drones {
        if Some(d.owner_id) == my_id {
            let (dx, dy, _) = s.smoother.drone_state(d.id, (d.x, d.y));
            s.vision_cache.push(VisionArea { x: dx, y: dy, radius: unit_r });
        }
    }
}

/// Проверяет, допустим ли Гиперпрыжок в `(to_x, to_y)` (для зелёного/красного превью и клика).
pub fn can_teleport_preview(s: &ClientState, to_x: f32, to_y: f32) -> bool {
    if s.net.is_teleport_busy() {
        return false;
    }
    let cost = movement::teleport_cost(&s.base, s.base_origin.0, s.base_origin.1, to_x, to_y, &s.balance);
    if s.economy.energy < cost {
        return false;
    }

    let mut other_disks = Vec::new();
    let node_r = (s.balance.buildings.node_hex_radius as f32 + 0.5) * s.balance.world.hex_size;
    for other in &s.net.data.other_bases {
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
                let (cx, cy) = grid::axial_to_pixel(slot.coord(), s.balance.world.hex_size);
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

    let my_id = s.net.my_player_id().unwrap_or(0);
    movement::can_teleport_to(my_id, &s.base, to_x, to_y, &s.vision_cache, &other_disks, &s.balance)
}

pub fn count_my_drones(s: &ClientState) -> (u32, u32) {
    let (mut squad, mut garrison) = (0, 0);
    let my_id = s.net.my_player_id();
    for d in &s.net.data.drones {
        if Some(d.owner_id) == my_id {
            match d.role {
                NetDroneRole::Squad => squad += 1,
                NetDroneRole::Garrison => garrison += 1,
            }
        }
    }
    (squad, garrison)
}

/// Возвращает центроид живых отрядных дронов (или центр базы, если в отряде никого нет).
pub fn squad_centroid(s: &ClientState) -> (f32, f32) {
    let my_id = s.net.my_player_id();
    let (mut sx, mut sy, mut count) = (0.0f32, 0.0f32, 0u32);
    for d in &s.net.data.drones {
        if Some(d.owner_id) == my_id && d.role == NetDroneRole::Squad {
            let (x, y, _) = s.smoother.drone_state(d.id, (d.x, d.y));
            sx += x;
            sy += y;
            count += 1;
        }
    }
    if count > 0 {
        (sx / count as f32, sy / count as f32)
    } else {
        s.my_render_origin()
    }
}

pub fn is_inside_dock(s: &ClientState, wx: f32, wy: f32) -> bool {
    let origin = s.my_render_origin();
    let r_dock = drone::dock_radius(s.base.welzl().radius, &s.balance);
    (wx - origin.0).hypot(wy - origin.1) <= r_dock
}

pub fn find_enemy_building_at(s: &ClientState, wx: f32, wy: f32) -> Option<(u32, SlotId)> {
    let hex_size = s.balance.world.hex_size;
    for other in &s.net.data.other_bases {
        let origin = s.smoother.base_pos(other.player_id, (other.x, other.y));
        for b in &other.buildings {
            let Some(slot) = net::decode_slot(b.slot) else {
                continue;
            };
            let (cx, cy) = grid::axial_to_pixel(slot.coord(), hex_size);
            let r = s.balance.buildings.spec(net::decode_kind(b.kind)).radius;
            if (origin.0 + cx - wx).hypot(origin.1 + cy - wy) <= r + 4.0 {
                return Some((other.player_id, slot));
            }
        }
    }
    None
}

/// Отправляет приказ отряду на сервер; цель и переключение камеры придут из `Snapshot` без гонок.
pub fn issue_squad_order(s: &mut ClientState, wx: f32, wy: f32) {
    s.mode = InteractionMode::neutral();
    if let Some((enemy_id, slot)) = find_enemy_building_at(s, wx, wy) {
        s.net.send(&ClientMsg::SquadOrderEntity {
            target_player_id: enemy_id,
            slot: net::encode_slot(slot),
        });
    } else {
        s.net.send(&ClientMsg::SquadOrderPoint { x: wx, y: wy });
    }
}

/// Фиксированный слот Ядра своей базы (`(0, 0)`).
pub fn hq_slot() -> SlotId {
    SlotId::Full(grid::AxialCoord { q: 0, r: 0 })
}

/// Показывает короткий тост в HUD на `TOAST_DURATION_SEC` секунд.
pub fn show_toast(s: &mut ClientState, message: String) {
    s.toast = Some((message, TOAST_DURATION_SEC));
}

/// Обновляет EMA-счётчик FPS и таймер скрытия тоста в каждом кадре (`step_frame`).
pub fn step_hud_timers(s: &mut ClientState, dt: f32) {
    if dt > 0.001 {
        let inst_fps = (1.0 / dt).clamp(1.0, 240.0);
        s.fps += (inst_fps - s.fps) * FPS_EMA_ALPHA;
    }
    if let Some((_, ref mut rem)) = s.toast {
        *rem -= dt;
        if *rem <= 0.0 {
            s.toast = None;
        }
    }
}

/// Считает занятый и максимальный `supply` дронов игрока (по живым дронам и Казармам).
pub fn count_supply(s: &ClientState) -> (u32, u32) {
    let my_id = s.net.my_player_id();
    let mut used: u32 = 0;
    for d in &s.net.data.drones {
        if Some(d.owner_id) == my_id {
            let kind = DroneKind::from_u8(d.kind.to_u8()).unwrap_or(DroneKind::Raider);
            used += u32::from(s.balance.drones.spec(kind).supply_cost);
        }
    }
    let mut cap: u32 = 0;
    for b in s.base.buildings().values() {
        if b.kind == BuildingKind::Barracks {
            cap += u32::from(s.balance.buildings.level(BuildingKind::Barracks, b.level).supply_cap);
        }
    }
    (used, cap)
}

/// Ищет свой модуль в мировой точке `(wx, wy)` (сначала полный слот, затем ближайший ромб).
pub fn find_my_building_at(s: &ClientState, wx: f32, wy: f32) -> Option<SlotId> {
    let origin = s.my_render_origin();
    let (lx, ly) = (wx - origin.0, wy - origin.1);
    let hex_size = s.balance.world.hex_size;
    let coord = grid::pixel_to_axial(lx, ly, hex_size);
    let full = SlotId::Full(coord);
    if s.base.has_building(full) {
        return Some(full);
    }
    let rh = SlotId::Rhombus(coord, grid::nearest_rhombus(lx, ly, coord, hex_size));
    s.base.has_building(rh).then_some(rh)
}

pub fn try_select_module_at(s: &mut ClientState, wx: f32, wy: f32) -> bool {
    let next = find_my_building_at(s, wx, wy);
    let next_mode = InteractionMode::Neutral { selected: next };
    let changed = s.mode != next_mode;
    s.mode = next_mode;
    changed
}

/// Применяет действие редактирования (апгрейд/ремонт/продажа) к конкретному слоту (кнопки карточки и Ядра).
pub fn apply_to_slot(s: &mut ClientState, slot: SlotId, tool: EditTool) -> bool {
    let ok = tools::apply_edit(tool, slot, &mut s.base, &mut s.economy, &mut s.net, &s.balance);
    if ok {
        if tool == EditTool::Sell {
            s.mode = InteractionMode::neutral();
        }
        rebuild_vision_cache(s);
    }
    ok
}

pub fn toggle_barracks_pause(s: &mut ClientState) -> bool {
    let Some(slot) = s.mode.selected_slot() else {
        return false;
    };
    let Some((paused, kind)) = s.base.buildings().get(&slot).and_then(|b| b.barracks_info()) else {
        return false;
    };
    if building::set_barracks_mode(&mut s.base, slot, !paused, kind, &s.balance).is_ok() {
        s.net.queue_predicted(PendingAction::SetBarracksMode(slot, !paused, kind));
        true
    } else {
        false
    }
}

pub fn set_barracks_drone(s: &mut ClientState, kind_code: u8) -> bool {
    let Some(slot) = s.mode.selected_slot() else {
        return false;
    };
    let Some((paused, _)) = s.base.buildings().get(&slot).and_then(|b| b.barracks_info()) else {
        return false;
    };
    let Some(kind) = DroneKind::from_u8(kind_code) else {
        return false;
    };
    if building::set_barracks_mode(&mut s.base, slot, paused, kind, &s.balance).is_ok() {
        s.net.queue_predicted(PendingAction::SetBarracksMode(slot, paused, kind));
        true
    } else {
        false
    }
}

pub fn set_turret_mode(s: &mut ClientState, mode: u8) -> bool {
    let Some(slot) = s.mode.selected_slot() else {
        return false;
    };
    let Some(t_mode) = TurretMode::from_u8(mode) else {
        return false;
    };
    if building::set_turret_mode(&mut s.base, slot, t_mode, &s.balance).is_ok() {
        s.net.queue_predicted(PendingAction::SetTurretMode(slot, t_mode));
        true
    } else {
        false
    }
}
