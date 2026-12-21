//! Тактические хелперы клиента (`stratio-wasm`):
//! кэш кругов обзора (через `stratio_core::vision`), превью Гиперпрыжка (`arena::node_disk_radius`),
//! разбор нейтрального клика/тапа, выбор модулей базы и приказы отряду.

use stratio_core::arena;
use stratio_core::building;
use stratio_core::movement::{self, BaseDisk};
use stratio_core::types::{BuildingKind, DroneKind, OrderTarget, SlotId, StaticTargetRef, TargetSlot, TurretMode};
use stratio_core::vision::{self, VisionArea};
use stratio_protocol::{ClientMsg, NetDroneRole};

use crate::input::TapEvent;
use crate::net::{self, PendingAction, SquadCmd};
use crate::state::ClientState;
use crate::tools::{self, EditTool, InteractionMode};

/// Длительность показа тоста ошибки (`ActionError`) в секундах.
const TOAST_DURATION_SEC: f32 = 2.6;
/// Коэффициент EMA-сглаживания счётчика FPS для отладочной панели `DBG`.
const FPS_EMA_ALPHA: f32 = 0.12;

/// Пересчитывает кэш кругов обзора по единой формуле `vision::collect_base_vision` + сглаженные дроны.
pub fn rebuild_vision_cache(s: &mut ClientState) {
    let origin = s.my_render_origin();
    s.vision_cache = vision::collect_base_vision(origin.0, origin.1, &s.base, &s.balance);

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
    if s.economy.energy() < cost {
        return false;
    }

    let mut other_disks = Vec::new();
    let node_r = arena::node_disk_radius(&s.balance);
    for other in &s.net.data.other_bases {
        other_disks.push(BaseDisk {
            owner_id: other.player_id,
            x: other.x,
            y: other.y,
            radius: other.zone_radius,
        });
        for b in &other.buildings {
            if net::decode_building_kind(b.kind) == BuildingKind::Node
                && let Some(slot) = net::decode_slot(b.slot)
            {
                let (cx, cy) = stratio_core::grid::axial_to_pixel(slot.coord(), s.balance.world.hex_size);
                other_disks.push(BaseDisk {
                    owner_id: other.player_id,
                    x: other.x + cx,
                    y: other.y + cy,
                    radius: node_r,
                });
            }
        }
    }

    let my_id = s.net.my_player_id().unwrap_or(0);
    movement::can_teleport_to(my_id, &s.base, to_x, to_y, &s.vision_cache, &other_disks, &s.balance)
}

/// Обрабатывает короткий клик/тап в нейтральном режиме (`ПКМ`, `ЛКМ`, тач-дабл-тап, фокус/движение).
pub fn handle_neutral_tap(s: &mut ClientState, tap: TapEvent, wx: f32, wy: f32, now_ms: f64) -> bool {
    if tap.button == 2 {
        if let Some(target_ref) = find_focus_target_at(s, wx, wy) {
            s.base_route_target = Some((wx, wy));
            s.net.send(&ClientMsg::BaseOrder {
                target: Some(net::encode_order_target(OrderTarget::Focus(target_ref))),
            });
        } else {
            if s.base.count_kind(BuildingKind::Engine) > 0 {
                s.base_route_target = Some((wx, wy));
                s.camera.focus_base_target(wx, wy);
            }
            s.net.send(&ClientMsg::BaseOrder {
                target: Some(net::encode_order_target(OrderTarget::Point { x: wx, y: wy })),
            });
        }
        return true;
    }
    if tap.button != 0 {
        return false;
    }

    let inside_dock = is_inside_dock(s, wx, wy);
    if s.camera.is_drones() {
        if inside_dock {
            recall_home(s);
        } else {
            issue_squad_order(s, wx, wy);
        }
        return true;
    }
    if tap.is_touch {
        if !inside_dock && s.controls.record_touch_tap(now_ms, tap.x, tap.y) {
            issue_squad_order(s, wx, wy);
            return true;
        }
        if let Some(slot) = find_my_building_at(s, wx, wy) {
            let next_mode = InteractionMode::Neutral { selected: Some(slot) };
            let changed = s.mode != next_mode;
            s.mode = next_mode;
            return changed;
        }
        s.mode = InteractionMode::neutral();
        if let Some(target_ref) = find_focus_target_at(s, wx, wy) {
            s.base_route_target = Some((wx, wy));
            s.net.send(&ClientMsg::BaseOrder {
                target: Some(net::encode_order_target(OrderTarget::Focus(target_ref))),
            });
        } else if s.base.count_kind(BuildingKind::Engine) > 0 {
            s.base_route_target = Some((wx, wy));
            s.camera.focus_base_target(wx, wy);
            s.net.send(&ClientMsg::BaseOrder {
                target: Some(net::encode_order_target(OrderTarget::Point { x: wx, y: wy })),
            });
        }
        return true;
    }
    if inside_dock {
        try_select_module_at(s, wx, wy)
    } else {
        issue_squad_order(s, wx, wy);
        true
    }
}

/// Отзывает отряд домой (с клиентским предиктом) и возвращает камеру на базу.
pub fn recall_home(s: &mut ClientState) {
    s.mode = InteractionMode::neutral();
    s.squad_target = None;
    s.net.send_squad_order(None, SquadCmd::RecallHome);
    s.camera.reset_to_base();
}

/// Считает число дронов игрока в активном отряде.
pub fn count_squad_drones(s: &ClientState) -> u32 {
    let my_id = s.net.my_player_id();
    s.net
        .data
        .drones
        .iter()
        .filter(|d| Some(d.owner_id) == my_id && d.role == NetDroneRole::Squad)
        .count() as u32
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
    let welzl = s.base.welzl();
    let r_dock = arena::dock_radius(welzl.radius, &s.balance);
    (wx - (origin.0 + welzl.x)).hypot(wy - (origin.1 + welzl.y)) <= r_dock
}

pub fn find_enemy_building_at(s: &ClientState, wx: f32, wy: f32) -> Option<(u32, SlotId)> {
    let hex_size = s.balance.world.hex_size;
    let mut best: Option<((u32, SlotId), f32)> = None;
    for other in &s.net.data.other_bases {
        let origin = s.smoother.base_pos(other.player_id, (other.x, other.y));
        for b in &other.buildings {
            let Some(slot) = net::decode_slot(b.slot) else {
                continue;
            };
            let (bx, by) = arena::slot_world_pos(origin.0, origin.1, slot, hex_size);
            let r = s.balance.buildings.spec(net::decode_building_kind(b.kind)).radius;
            let dist = (bx - wx).hypot(by - wy);
            if dist <= r + 4.0 && best.is_none_or(|(_, bd)| dist < bd) {
                best = Some(((other.player_id, slot), dist));
            }
        }
    }
    best.map(|(hit, _)| hit)
}

fn find_focus_target_at(s: &ClientState, wx: f32, wy: f32) -> Option<StaticTargetRef> {
    if let Some((owner_id, slot)) = find_enemy_building_at(s, wx, wy) {
        Some(StaticTargetRef::Building(TargetSlot { owner_id, slot }))
    } else if let Some(attr_id) = find_attractor_at(s, wx, wy) {
        Some(StaticTargetRef::Attractor(attr_id))
    } else {
        find_crystal_at(s, wx, wy).map(StaticTargetRef::Crystal)
    }
}

pub fn find_attractor_at(s: &ClientState, wx: f32, wy: f32) -> Option<u32> {
    for attr in &s.net.data.attractors {
        if attr.hp > 0.0 && (attr.x - wx).hypot(attr.y - wy) <= attr.radius + 6.0 {
            return Some(attr.id);
        }
    }
    None
}

pub fn find_crystal_at(s: &ClientState, wx: f32, wy: f32) -> Option<u32> {
    for crystal in &s.net.data.crystals {
        if crystal.hp > 0.0 && (crystal.x - wx).hypot(crystal.y - wy) <= crystal.radius + 8.0 {
            return Some(crystal.id);
        }
    }
    None
}

/// Отправляет приказ отряду на сервер с мгновенным клиентским предиктом цели и камеры.
pub fn issue_squad_order(s: &mut ClientState, wx: f32, wy: f32) {
    s.mode = InteractionMode::neutral();
    s.squad_target = Some((wx, wy));
    s.camera.focus_drones(Some((wx, wy)));
    let target = match find_focus_target_at(s, wx, wy) {
        Some(target_ref) => OrderTarget::Focus(target_ref),
        None => OrderTarget::Point { x: wx, y: wy },
    };
    s.net.send_squad_order(Some((wx, wy)), SquadCmd::Order(target));
}

/// Фиксированный слот Ядра своей базы (`(0, 0)`).
pub fn hq_slot() -> SlotId {
    SlotId::Full(stratio_core::grid::AxialCoord { q: 0, r: 0 })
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
            let kind = net::decode_drone_kind(d.kind);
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
    let local_x = wx - origin.0;
    let local_y = wy - origin.1;
    let hex_size = s.balance.world.hex_size;
    let coord = stratio_core::grid::pixel_to_axial(local_x, local_y, hex_size);
    let full = SlotId::Full(coord);
    if s.base.has_building(full) {
        return Some(full);
    }
    let rh = SlotId::Rhombus(coord, stratio_core::grid::nearest_rhombus(local_x, local_y, coord, hex_size));
    s.base.has_building(rh).then_some(rh)
}

pub fn try_select_module_at(s: &mut ClientState, wx: f32, wy: f32) -> bool {
    let next = find_my_building_at(s, wx, wy);
    let next_mode = InteractionMode::Neutral { selected: next };
    let changed = s.mode != next_mode;
    s.mode = next_mode;
    changed
}

/// Сбрасывает локальные цели базы/отряда и уводит камеру на базу после апгрейда Ядра.
pub fn on_hq_upgraded(s: &mut ClientState) {
    s.squad_target = None;
    s.base_route_target = None;
    s.camera.reset_to_base();
}

/// Применяет действие редактирования (апгрейд/ремонт/продажа) к конкретному слоту (кнопки карточки и Ядра).
pub fn apply_to_slot(s: &mut ClientState, slot: SlotId, tool: EditTool) -> bool {
    let ok = tools::apply_edit(tool, slot, &mut s.base, &mut s.economy, &mut s.net, &s.balance);
    if ok {
        if tool == EditTool::Sell {
            s.mode = InteractionMode::neutral();
        } else if tool == EditTool::Upgrade && slot == hq_slot() {
            on_hq_upgraded(s);
        }
        rebuild_vision_cache(s);
    }
    ok
}

pub fn set_barracks_drone(s: &mut ClientState, kind_code: u8) -> bool {
    let Some(slot) = s.mode.selected_slot() else {
        return false;
    };
    let Some(kind) = DroneKind::from_u8(kind_code) else {
        return false;
    };
    if building::set_barracks_mode(&mut s.base, slot, kind, &s.balance).is_ok() {
        s.net.queue_predicted(PendingAction::SetBarracksMode(slot, kind));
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
