//! Тактические хелперы клиента (`stratio-wasm`):
//! кэш кругов обзора (через `stratio_core::vision`), превью Гиперпрыжка (`arena::node_disk_radius`),
//! разбор нейтрального клика/тапа, выбор модулей базы и приказы отряду.

use stratio_core::arena;
use stratio_core::building::{self, BaseAction};
use stratio_core::drone;
use stratio_core::movement;
use stratio_core::vision::{self, VisionArea};
use stratio_types::{
    AxialCoord, BuildingKind, DroneKind, DroneRole, OrderTarget, SlotId, StaticTargetRef,
    TargetSlot, TurretMode,
};

use crate::input::TapEvent;
use crate::net::{SquadCmd, TeleportState};
use crate::state::ClientState;
use crate::tools::{self, EditTool, InteractionMode};

/// Длительность показа тоста ошибки (`ActionError`) в секундах.
const TOAST_DURATION_SEC: f32 = 2.6;
/// Коэффициент EMA-сглаживания счётчика FPS для отладочной панели `DBG`.
const FPS_EMA_ALPHA: f32 = 0.12;

/// Пересчитывает кэш кругов обзора по единой формуле `vision::collect_base_vision` + сглаженные дроны.
pub fn rebuild_vision_cache(s: &mut ClientState) {
    let origin = s.my_render_origin();
    s.vision_cache = vision::collect_base_vision(origin.0, origin.1, &s.pred.base, &s.balance);

    let unit_r = s.balance.drones.unit_vision_radius;
    let my_id = s.net.my_player_id();
    for d in &s.net.data.drones {
        if Some(d.owner_id) == my_id {
            let (dx, dy, _) = s.smoother.drone_state(d.id, (d.x, d.y));
            s.vision_cache.push(VisionArea { x: dx, y: dy, radius: unit_r });
        }
    }
}

/// Собирает физические диски всех чужих баз (Ядро + Узлы) для проверок телепорта.
fn collect_other_disks(s: &ClientState) -> Vec<movement::BaseDisk> {
    let mut other_disks = Vec::new();
    for other in &s.net.data.other_bases {
        let mut hq_level = 1u8;
        let mut nodes = Vec::new();
        for b in &other.buildings {
            match b.kind {
                BuildingKind::Hq => hq_level = b.level,
                BuildingKind::Node => nodes.push(b.slot.coord()),
                _ => {}
            }
        }
        other_disks.extend(movement::collect_disks_from_nodes(
            other.player_id,
            other.x,
            other.y,
            hq_level,
            &nodes,
            &s.balance,
        ));
    }
    other_disks
}

/// Проверяет, допустим ли Гиперпрыжок в `(to_x, to_y)` (для зелёного/красного превью и клика).
pub fn can_teleport_preview(s: &ClientState, to_x: f32, to_y: f32) -> bool {
    if s.pred.is_teleporting() {
        return false;
    }
    let cost = movement::teleport_cost(
        &s.pred.base,
        s.pred.base_origin.0,
        s.pred.base_origin.1,
        to_x,
        to_y,
        &s.balance,
    );
    if s.pred.economy.energy() < cost {
        return false;
    }

    let other_disks = collect_other_disks(s);
    let my_id = s.net.my_player_id().unwrap_or(0);
    movement::can_teleport_to(my_id, &s.pred.base, to_x, to_y, &s.vision_cache, &other_disks, &s.balance)
}

/// Ищет ближайшую валидную и доступную по Энергии точку Гиперпрыжка рядом с `(wx, wy)`.
/// 1) Проверка исходной точки. 2) Быстрая аналитическая проекция. 3) Фоллбэк по кольцам и лучу к базе.
pub fn find_nearest_valid_teleport(s: &ClientState, wx: f32, wy: f32) -> Option<(f32, f32)> {
    if s.pred.is_teleporting() || !wx.is_finite() || !wy.is_finite() {
        return None;
    }

    let other_disks = collect_other_disks(s);
    let my_id = s.net.my_player_id().unwrap_or(0);
    let origin = s.pred.base_origin;
    let energy = s.pred.economy.energy();
    let is_valid = |tx: f32, ty: f32| {
        if !tx.is_finite() || !ty.is_finite() {
            return false;
        }
        let cost = movement::teleport_cost(&s.pred.base, origin.0, origin.1, tx, ty, &s.balance);
        energy >= cost
            && movement::can_teleport_to(
                my_id,
                &s.pred.base,
                tx,
                ty,
                &s.vision_cache,
                &other_disks,
                &s.balance,
            )
    };

    if is_valid(wx, wy) {
        return Some((wx, wy));
    }

    // 2. Быстрая аналитическая проекция в границы кольца/арены, обзор и вне чужих дисков.
    let (mut px, mut py) = (wx, wy);
    let hq_level = s.pred.base.hq_level();
    let min_border = arena::min_ring_border(hq_level, &s.balance);
    let base_r = arena::zone_radius(hq_level, &s.balance);
    let min_r = if min_border > 0.0 { min_border + base_r + 2.0 } else { 0.0 };
    let max_r = (s.balance.world.map_radius - base_r - 2.0).max(min_r);
    let dist_center = px.hypot(py);
    if dist_center > max_r && dist_center > 1e-4 {
        let k = max_r / dist_center;
        px *= k;
        py *= k;
    } else if dist_center < min_r {
        if dist_center > 1e-4 {
            let k = min_r / dist_center;
            px *= k;
            py *= k;
        } else {
            px = min_r;
            py = 0.0;
        }
    }

    if !vision::is_point_visible(px, py, &s.vision_cache, 0.0)
        && let Some(v) = s.vision_cache.iter().min_by(|a, b| {
            let da = (px - a.x).hypot(py - a.y) - a.radius;
            let db = (px - b.x).hypot(py - b.y) - b.radius;
            da.total_cmp(&db)
        })
    {
        let dx = px - v.x;
        let dy = py - v.y;
        let d = dx.hypot(dy);
        let safe_r = (v.radius - 2.0).max(0.0);
        if d > safe_r && d > 1e-4 {
            px = v.x + (dx / d) * safe_r;
            py = v.y + (dy / d) * safe_r;
        }
    }

    let my_disks = movement::collect_base_disks(my_id, px, py, &s.pred.base, &s.balance);
    for disk in &my_disks {
        for other in &other_disks {
            let dx = disk.x - other.x;
            let dy = disk.y - other.y;
            let d = dx.hypot(dy);
            let min_d = disk.radius + other.radius + 2.0;
            if d < min_d {
                let (nx, ny) = if d > 1e-4 { (dx / d, dy / d) } else { (1.0, 0.0) };
                let push = min_d - d;
                px += nx * push;
                py += ny * push;
            }
        }
    }

    if is_valid(px, py) {
        return Some((px, py));
    }

    // 3. Фоллбэк: концентрические кольца вокруг исходной/спроецированной точки + луч к базе.
    let mut best: Option<((f32, f32), f32)> = None;
    let mut consider = |cx: f32, cy: f32| {
        let d_sq = (cx - wx).powi(2) + (cy - wy).powi(2);
        if best.is_none_or(|(_, bd)| d_sq < bd) && is_valid(cx, cy) {
            best = Some(((cx, cy), d_sq));
        }
    };

    const RADII: [f32; 7] = [24.0, 52.0, 90.0, 140.0, 200.0, 280.0, 380.0];
    const DIRS: usize = 20;
    let centers: &[(f32, f32)] = if (px - wx).hypot(py - wy) > 1.0 {
        &[(wx, wy), (px, py)]
    } else {
        &[(wx, wy)]
    };
    for &(ox, oy) in centers {
        for &r in &RADII {
            for i in 0..DIRS {
                let angle = (i as f32 / DIRS as f32) * std::f32::consts::TAU;
                consider(ox + angle.cos() * r, oy + angle.sin() * r);
            }
        }
    }

    const RAY_STEPS: usize = 12;
    for i in 1..=RAY_STEPS {
        let t = i as f32 / RAY_STEPS as f32;
        consider(wx + (origin.0 - wx) * t, wy + (origin.1 - wy) * t);
    }

    best.map(|(pt, _)| pt)
}

/// Запускает Гиперпрыжок с мгновенным клиентским предиктом состояния и списания энергии.
pub fn start_teleport(s: &mut ClientState, to_x: f32, to_y: f32) {
    let cost = movement::teleport_cost(
        &s.pred.base,
        s.pred.base_origin.0,
        s.pred.base_origin.1,
        to_x,
        to_y,
        &s.balance,
    );
    let _ = s.pred.economy.spend_energy(cost);
    s.pred.teleport = TeleportState::Pending { target_x: to_x, target_y: to_y };
    s.pred.base_target = None;
    s.net.send_base_teleport(to_x, to_y);
    s.mode = InteractionMode::neutral();
}

/// Единый приказ базе (движение к точке или фокус по цели) для ПКМ и тач-клика.
fn issue_base_order(s: &mut ClientState, wx: f32, wy: f32, send_point_without_engine: bool) {
    if let Some(target_ref) = find_focus_target_at(s, wx, wy) {
        s.pred.base_target = Some((wx, wy));
        s.net.send_base_order(Some((wx, wy)), Some(OrderTarget::Focus(target_ref)));
    } else if s.pred.base.count_kind(BuildingKind::Engine) > 0 {
        s.pred.base_target = Some((wx, wy));
        s.camera.focus_base_target(wx, wy);
        s.net.send_base_order(Some((wx, wy)), Some(OrderTarget::Point { x: wx, y: wy }));
    } else if send_point_without_engine {
        s.net.send_base_order(Some((wx, wy)), Some(OrderTarget::Point { x: wx, y: wy }));
    }
}

/// Обрабатывает короткий клик/тап в нейтральном режиме (`ПКМ`, `ЛКМ`, тач-дабл-тап, фокус/движение).
pub fn handle_neutral_tap(s: &mut ClientState, tap: TapEvent, wx: f32, wy: f32, now_ms: f64) -> bool {
    if tap.button == 2 {
        issue_base_order(s, wx, wy, true);
        return true;
    }
    if tap.button != 0 {
        return false;
    }

    let on_my_base = is_on_my_base(s, wx, wy);
    if s.camera.is_drones() {
        if on_my_base && find_focus_target_at(s, wx, wy).is_none() {
            recall_home(s);
        } else {
            issue_squad_order(s, wx, wy);
        }
        return true;
    }
    if tap.is_touch {
        if !on_my_base && s.controls.record_touch_tap(now_ms, tap.x, tap.y) {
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
        issue_base_order(s, wx, wy, false);
        return true;
    }
    if on_my_base {
        try_select_module_at(s, wx, wy)
    } else {
        issue_squad_order(s, wx, wy);
        true
    }
}

/// Отзывает отряд домой (с клиентским предиктом) и возвращает камеру на базу.
pub fn recall_home(s: &mut ClientState) {
    s.mode = InteractionMode::neutral();
    s.pred.squad_target = None;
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
        .filter(|d| Some(d.owner_id) == my_id && d.role == DroneRole::Squad)
        .count() as u32
}

/// Возвращает центроид живых отрядных дронов (или центр базы, если в отряде никого нет).
pub fn squad_centroid(s: &ClientState) -> (f32, f32) {
    let my_id = s.net.my_player_id();
    let (mut sx, mut sy, mut count) = (0.0f32, 0.0f32, 0u32);
    for d in &s.net.data.drones {
        if Some(d.owner_id) == my_id && d.role == DroneRole::Squad {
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

/// Возвращает `true`, если мировая точка попадает в открытый гекс или здание своей базы.
pub fn is_on_my_base(s: &ClientState, wx: f32, wy: f32) -> bool {
    let origin = s.my_render_origin();
    let local_x = wx - origin.0;
    let local_y = wy - origin.1;
    let hex_size = s.balance.world.hex_size;
    let coord = stratio_core::grid::pixel_to_axial(local_x, local_y, hex_size);
    s.pred.base.open_hexes().contains(&coord) || find_my_building_at(s, wx, wy).is_some()
}

pub fn is_inside_dock(s: &ClientState, wx: f32, wy: f32) -> bool {
    let origin = s.my_render_origin();
    let welzl = s.pred.base.welzl();
    let r_dock = arena::dock_radius(welzl.radius, &s.balance);
    (wx - (origin.0 + welzl.x)).hypot(wy - (origin.1 + welzl.y)) <= r_dock
}

pub fn find_enemy_building_at(s: &ClientState, wx: f32, wy: f32) -> Option<(u32, SlotId)> {
    let hex_size = s.balance.world.hex_size;
    let mut best: Option<((u32, SlotId), f32)> = None;
    for other in &s.net.data.other_bases {
        let origin = s.smoother.base_pos(other.player_id, (other.x, other.y));
        for b in &other.buildings {
            let (bx, by) = arena::slot_world_pos(origin.0, origin.1, b.slot, hex_size);
            let r = s.balance.buildings.spec(b.kind).radius;
            let dist = (bx - wx).hypot(by - wy);
            if dist <= r + 4.0 && best.is_none_or(|(_, bd)| dist < bd) {
                best = Some(((other.player_id, b.slot), dist));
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
    s.pred.squad_target = Some((wx, wy));
    s.camera.focus_drones(Some((wx, wy)));
    let target = match find_focus_target_at(s, wx, wy) {
        Some(target_ref) => OrderTarget::Focus(target_ref),
        None => OrderTarget::Point { x: wx, y: wy },
    };
    s.net.send_squad_order(Some((wx, wy)), SquadCmd::Order(target));
}

/// Фиксированный слот Ядра своей базы (`(0, 0)`).
pub fn hq_slot() -> SlotId {
    SlotId::Full(AxialCoord { q: 0, r: 0 })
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
            used += u32::from(s.balance.drones.spec(d.kind).supply_cost);
        }
    }
    let cap = drone::total_supply_cap(&s.pred.base, &s.balance) as u32;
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
    if s.pred.base.has_building(full) {
        return Some(full);
    }
    let rh = SlotId::Rhombus(coord, stratio_core::grid::nearest_rhombus(local_x, local_y, coord, hex_size));
    s.pred.base.has_building(rh).then_some(rh)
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
    s.pred.squad_target = None;
    s.pred.base_target = None;
    s.camera.reset_to_base();
}

/// Применяет действие редактирования (апгрейд/ремонт/продажа) к конкретному слоту (кнопки карточки и Ядра).
pub fn apply_to_slot(s: &mut ClientState, slot: SlotId, tool: EditTool) -> bool {
    let is_teleporting = s.pred.is_teleporting();
    let ok = tools::apply_edit(
        tool,
        slot,
        &mut s.pred.base,
        &mut s.pred.economy,
        is_teleporting,
        &mut s.net,
        &s.balance,
    );
    if ok {
        if tool == EditTool::Sell {
            s.mode = InteractionMode::neutral();
        } else if tool == EditTool::Upgrade && slot == hq_slot() {
            on_hq_upgraded(s);
        }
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
    let action = BaseAction::SetBarracksMode(slot, kind);
    let is_teleporting = s.pred.is_teleporting();
    if building::apply_base_action(
        &mut s.pred.base,
        &mut s.pred.economy,
        is_teleporting,
        action,
        &s.balance,
    )
    .is_ok()
    {
        s.net.queue_base_action(action);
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
    let action = BaseAction::SetTurretMode(slot, t_mode);
    let is_teleporting = s.pred.is_teleporting();
    if building::apply_base_action(
        &mut s.pred.base,
        &mut s.pred.economy,
        is_teleporting,
        action,
        &s.balance,
    )
    .is_ok()
    {
        s.net.queue_base_action(action);
        true
    } else {
        false
    }
}
