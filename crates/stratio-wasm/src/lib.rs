//! Тонкий WASM-фасад Stratio (`stratio-wasm`): экспортирует `ClientApp` в JS/TS через `wasm-bindgen`
//! с автогенерацией TypeScript-типов (`tsify-next`).
//! Делегирует состояние в `state`, тактику в `tactics`, ввод в `input`, рендер-DTO в `views`,
//! HUD-DTO в `hud_view`, сглаживание в `smoothing` и сеть в `net`.

mod arena_view;
mod camera;
mod hud_view;
mod input;
mod local_match;
mod net;
mod smoothing;
mod state;
mod tactics;
mod tools;
mod views;

use stratio_types::BuildingKind;
use wasm_bindgen::prelude::wasm_bindgen;

use hud_view::UiState;
use input::{KeyAction, KeyDownResult, MoveOutcome};
use net::NetClient;
use smoothing::SyncInput;
use state::ClientState;
use tools::{EditTool, InteractionMode};
use views::{ArenaConfigView, FrameView, MinimapView};

const MAX_FRAME_DT_SEC: f32 = 0.1;
const BRUSH_STEP_HEX_MULT: f32 = 0.45;
/// Скорость ручного пана камеры с клавиатуры (`WASD` / Стрелки) в экранных пикселях/сек.
const CAMERA_WASD_SPEED: f32 = 650.0;

/// Компактная диагностическая сводка сети, сервера и клиента для скрытого оверлея `?dbg=1`.
#[derive(tsify_next::Tsify, serde::Serialize)]
#[tsify(into_wasm_abi)]
pub struct NetDebugView {
    pub server_tick: u32,
    pub last_ack_seq: u32,
    pub pending_cmds: u32,
    pub rtt_ms: i32,
    pub server_tps: f32,
    pub tick_avg_ms: f32,
    pub tick_max_ms: f32,
    pub p1_ms: f32,
    pub step_ms: f32,
    pub snap_ms: f32,
    pub bases: u16,
    pub drones: u16,
    pub clients: u16,
    pub fps: f32,
}

#[wasm_bindgen]
pub struct ClientApp {
    s: ClientState,
}

#[wasm_bindgen]
impl ClientApp {
    #[wasm_bindgen(constructor)]
    pub fn new(view_w: f32, view_h: f32) -> Self {
        Self { s: ClientState::new(view_w, view_h) }
    }

    // --- Сеть ---

    pub fn enable_online(&mut self, nickname: &str, join_token: &str) {
        self.s.reset_match();
        self.s.net.start_online(nickname, join_token, &self.s.balance);
    }

    pub fn on_disconnect(&mut self) {
        self.s.reset_match();
        self.s.net.on_disconnect(&self.s.balance);
    }

    fn sync_teleport_aim(&mut self) {
        if !self.s.net.is_active() {
            return;
        }
        let active = self.s.mode.is_teleport_mode();
        if active != self.s.sent_teleport_aim {
            self.s.sent_teleport_aim = active;
            self.s.net.send_teleport_aim(active);
        }
    }

    pub fn take_outgoing(&mut self) -> Option<Vec<u8>> {
        self.sync_teleport_aim();
        self.s.net.take_outgoing()
    }

    pub fn build_ping_packet(&self, now_ms: u32) -> Vec<u8> {
        NetClient::build_ping(now_ms)
    }

    pub fn rtt_ms(&self) -> i32 {
        self.s.net.rtt_ms.map_or(-1, |ms| ms as i32)
    }

    pub fn net_debug(&self) -> NetDebugView {
        let m = self.s.net.server_metrics;
        NetDebugView {
            server_tick: self.s.net.data.server_tick,
            last_ack_seq: self.s.net.last_ack_seq(),
            pending_cmds: self.s.net.pending_count(),
            rtt_ms: self.s.net.rtt_ms.map_or(-1, |ms| ms as i32),
            server_tps: self.s.net.data.server_tps,
            tick_avg_ms: m.tick_avg_ms,
            tick_max_ms: m.tick_max_ms,
            p1_ms: m.p1_ms,
            step_ms: m.step_ms,
            snap_ms: m.snap_ms,
            bases: m.bases,
            drones: m.drones,
            clients: m.clients,
            fps: self.s.fps,
        }
    }

    pub fn take_last_error(&mut self) -> Option<String> {
        self.s.net.last_error.take()
    }

    pub fn on_server_packet(&mut self, bytes: &[u8], now_ms: u32) -> bool {
        let out = self.s.net.on_server_packet(
            bytes,
            now_ms,
            &mut self.s.pred,
            &self.s.balance,
        );
        if let Some(err) = out.error_toast {
            tactics::show_toast(&mut self.s, err);
        }
        if out.squad_cleared && self.s.camera.is_drones() {
            self.s.camera.reset_to_base();
        }
        if out.changed {
            self.s.camera.set_base_origin(self.s.pred.base_origin, out.recenter_camera);
            if out.base_jumped {
                self.s.camera.start_transfer_to_base();
            }
            if matches!(self.s.mode, InteractionMode::TeleportConfirm { .. })
                && self.s.pred.is_teleporting()
            {
                self.s.mode = InteractionMode::TeleportAim;
            }
            self.s.smoother.sync(SyncInput {
                server_tick: self.s.net.data.server_tick,
                my_id: self.s.net.my_player_id(),
                my_origin: self.s.pred.base_origin,
                my_base: &self.s.pred.base,
                other_bases: &self.s.net.data.other_bases,
                drones: &self.s.net.data.drones,
                crystals: &self.s.net.data.crystals,
                shots: &self.s.net.data.hitscan_shots,
                hex_size: self.s.balance.world.hex_size,
            });
        }
        out.changed
    }

    // --- Данные рендера и HUD (1 вызов `step_frame` на кадр) ---

    pub fn arena_config(&self) -> ArenaConfigView { views::arena_config(&self.s) }
    pub fn minimap(&self) -> MinimapView { views::minimap(&self.s) }
    pub fn ui_state(&self) -> UiState { hud_view::build_ui_state(&self.s) }
    pub fn unit_hex_vertices(&self) -> Vec<f32> { views::unit_hex_vertices() }
    pub fn unit_rhombus_vertices(&self, sector: u8) -> Vec<f32> { views::unit_rhombus_vertices(sector) }

    /// Покадровый шаг (60–144 FPS): локальный тик базы, сглаживание, камера, и единый `FrameView`.
    pub fn step_frame(&mut self, dt_sec: f32) -> FrameView {
        self.sync_teleport_aim();
        let dt = dt_sec.clamp(0.0, MAX_FRAME_DT_SEC);
        tactics::step_hud_timers(&mut self.s, dt);
        if let InteractionMode::TeleportConfirm {
            x,
            y,
            ref mut vis_x,
            ref mut vis_y,
        } = self.s.mode
        {
            let dx = x - *vis_x;
            let dy = y - *vis_y;
            if dx.hypot(dy) < 0.5 {
                *vis_x = x;
                *vis_y = y;
            } else {
                let alpha = 1.0 - (-dt * 14.0).exp();
                *vis_x += dx * alpha;
                *vis_y += dy * alpha;
            }
        }
        if self.s.net.is_active() {
            self.s.net.data.since_snapshot_sec += dt;
            stratio_core::tick::step_base_local(
                &mut self.s.pred.base,
                &mut self.s.pred.economy,
                dt,
                &self.s.balance,
            );
        }
        self.s.smoother.step(dt);
        if let Some((sx, sy)) = self.s.gesture.tick_long_press(dt) {
            let (wx, wy) = self.s.camera.screen_to_world(sx, sy);
            if tactics::can_long_press_base_order(&self.s, wx, wy) {
                self.s.mode = InteractionMode::neutral();
                self.s.controls.clear_double_tap();
                tactics::issue_base_order(&mut self.s, wx, wy, false, true);
                self.s.pending_haptic = true;
            }
        }
        tactics::rebuild_vision_cache(&mut self.s);
        if !tactics::has_drone_capability(&self.s) {
            self.s.pred.squad_target = None;
            if self.s.camera.is_drones() {
                self.s.camera.reset_to_base();
            }
        }

        if let Some((dx, dy)) = self.s.controls.move_direction() {
            let step = CAMERA_WASD_SPEED * dt;
            self.s.camera.pan_by_screen(-dx * step, -dy * step);
        }
        self.s.camera.step_follow(dt, self.s.my_render_origin());

        views::frame_view(&mut self.s)
    }

    // --- Тактические кнопки и модули базы ---

    pub fn btn_base(&mut self) {
        self.s.camera.reset_to_base();
    }

    pub fn btn_drones(&mut self) {
        if !tactics::has_drone_capability(&self.s) {
            return;
        }
        self.s.mode = InteractionMode::neutral();
        self.s.camera.focus_drones(self.s.pred.squad_target);
    }

    pub fn btn_toggle_auto_reinforce(&mut self) {
        if !tactics::has_drone_capability(&self.s) {
            return;
        }
        self.s.pred.auto_reinforce = !self.s.pred.auto_reinforce;
        self.s.net.send_auto_reinforce(self.s.pred.auto_reinforce);
    }

    pub fn btn_recall_home(&mut self) {
        tactics::recall_home(&mut self.s);
    }

    pub fn btn_teleport_aim(&mut self) {
        self.s.mode = if self.s.mode.is_teleport_mode() {
            InteractionMode::neutral()
        } else {
            tactics::maybe_show_teleport_hint(&mut self.s);
            InteractionMode::TeleportAim
        };
    }

    pub fn confirm_teleport(&mut self) -> bool {
        let InteractionMode::TeleportConfirm { x, y, .. } = self.s.mode else {
            return false;
        };
        let ok = tactics::can_teleport_preview(&self.s, x, y);
        if ok {
            tactics::start_teleport(&mut self.s, x, y);
        } else {
            // Если точка устарела (нет энергии/обзора или помеха), остаёмся в прицеливании.
            self.s.mode = InteractionMode::TeleportAim;
        }
        ok
    }

    pub fn cancel_teleport(&mut self) {
        if self.s.mode.is_teleport_mode() {
            self.s.mode = InteractionMode::neutral();
        }
    }

    pub fn btn_upgrade_hq(&mut self) -> bool {
        tactics::apply_to_slot(&mut self.s, tactics::hq_slot(), EditTool::Upgrade)
    }

    pub fn select_tool_code(&mut self, code: i8) {
        match EditTool::from_code(code) {
            Some(tool) if self.s.mode != InteractionMode::Edit(tool) => self.select_edit_tool(tool),
            _ => self.s.mode = InteractionMode::neutral(),
        }
    }

    // --- Камера и ввод ---

    pub fn resize(&mut self, view_w: f32, view_h: f32) { self.s.camera.set_viewport(view_w, view_h); }

    pub fn zoom_at(&mut self, sx: f32, sy: f32, factor: f32) {
        self.s.last_cursor = Some((sx, sy));
        self.s.camera.zoom_at(sx, sy, factor);
    }

    pub fn pointer_down(&mut self, id: i32, sx: f32, sy: f32, pointer_type: &str, button: i16) -> bool {
        let is_touch = pointer_type == "touch";
        self.s.last_input_is_touch = is_touch;
        self.s.last_cursor = if is_touch { None } else { Some((sx, sy)) };
        let (view_w, view_h) = self.s.camera.viewport();
        let in_edge_zoom = is_touch && input::edge_zoom_side_at(sx, sy, view_w, view_h) != 0;
        let origin = self.s.my_render_origin();
        let brush_world = if button == 0
            && !in_edge_zoom
            && !self.s.gesture.has_active()
            && let Some(tool) = self.s.mode.edit_tool()
        {
            let (wx, wy) = self.s.camera.screen_to_world(sx, sy);
            let slot = tool.slot_at_world(wx, wy, true, origin, &self.s.pred.base, &self.s.balance);
            tool.can_apply(
                slot,
                &self.s.pred.base,
                &self.s.pred.economy,
                self.s.pred.is_teleporting(),
                &self.s.balance,
            )
            .then_some((wx, wy))
        } else {
            None
        };

        if !self.s.gesture.on_down(id, sx, sy, is_touch, button, brush_world) {
            if self.s.gesture.is_pinch() {
                self.s.controls.clear_double_tap();
            }
            return false;
        }
        if let Some((wx, wy)) = brush_world {
            return self.apply_brush_point(wx, wy, true);
        }
        false
    }

    pub fn pointer_move(&mut self, id: i32, sx: f32, sy: f32) -> bool {
        if !self.s.gesture.is_touch_pointer(id) {
            self.s.last_cursor = Some((sx, sy));
        }
        let max_step = self.s.balance.world.hex_size * BRUSH_STEP_HEX_MULT;
        match self.s.gesture.on_move(id, sx, sy, max_step, &mut self.s.camera) {
            MoveOutcome::None => false,
            MoveOutcome::CameraMoved => {
                self.s.controls.clear_double_tap();
                false
            }
            MoveOutcome::EdgeZoomed { crossed_default } => {
                self.s.controls.clear_double_tap();
                if crossed_default {
                    self.s.pending_haptic = true;
                }
                false
            }
            MoveOutcome::BrushPoints(points) => {
                let mut changed = false;
                for (px, py) in points {
                    changed |= self.apply_brush_point(px, py, false);
                }
                changed
            }
        }
    }

    pub fn pointer_up(&mut self, id: i32, now_ms: f64) -> bool {
        let Some(tap) = self.s.gesture.on_up(id) else {
            return false;
        };
        let (wx, wy) = self.s.camera.screen_to_world(tap.x, tap.y);
        match self.s.mode {
            InteractionMode::TeleportAim | InteractionMode::TeleportConfirm { .. } => {
                if tap.button != 0 || !tactics::is_empty_teleport_area(&self.s, wx, wy) {
                    // ПКМ или клик по своей базе/цели сбрасывает телепорт и выполняет нейтральный клик.
                    self.s.mode = InteractionMode::neutral();
                    let _ = tactics::handle_neutral_tap(&mut self.s, tap, wx, wy, now_ms);
                    true
                } else if self.s.pred.is_teleporting() {
                    // Во время зарядки текущего прыжка не сбрасываем режим и не спамим ошибкой.
                    false
                } else if tap.is_touch {
                    if let Some((tx, ty)) = tactics::find_nearest_valid_teleport(&self.s, wx, wy) {
                        self.s.mode = InteractionMode::TeleportConfirm {
                            x: tx,
                            y: ty,
                            vis_x: wx,
                            vis_y: wy,
                        };
                        true
                    } else {
                        tactics::show_toast(
                            &mut self.s,
                            "Недостаточно энергии или нет свободной точки".to_string(),
                        );
                        false
                    }
                } else if tactics::can_teleport_preview(&self.s, wx, wy) {
                    if matches!(self.s.mode, InteractionMode::TeleportConfirm { .. }) {
                        self.s.mode = InteractionMode::TeleportConfirm {
                            x: wx,
                            y: wy,
                            vis_x: wx,
                            vis_y: wy,
                        };
                    } else {
                        tactics::start_teleport(&mut self.s, wx, wy);
                    }
                    true
                } else {
                    // Недопустимая точка по ЛКМ не сбрасывает режим — можно выбрать другую точку.
                    false
                }
            }
            InteractionMode::Edit(_) => {
                self.s.mode = InteractionMode::neutral();
                let _ = tactics::handle_neutral_tap(&mut self.s, tap, wx, wy, now_ms);
                true
            }
            InteractionMode::Neutral => tactics::handle_neutral_tap(&mut self.s, tap, wx, wy, now_ms),
        }
    }

    pub fn pointer_cancel(&mut self, id: i32) { self.s.gesture.on_cancel(id); }
    pub fn pointer_leave(&mut self) { self.s.last_cursor = None; }
    pub fn key_up(&mut self, code: &str) { self.s.controls.on_key_up(code); }
    pub fn clear_keys(&mut self) { self.s.controls.clear(); }

    pub fn key_down(&mut self, code: &str) -> bool {
        match self.s.controls.on_key_down(code) {
            KeyDownResult::MoveKey { prevent_default } => prevent_default,
            KeyDownResult::Action { action, prevent_default } => {
                match action {
                    KeyAction::SelectTool(tool) => self.select_edit_tool(tool),
                    KeyAction::ToggleTeleportAim => self.btn_teleport_aim(),
                    KeyAction::CancelMode => self.s.mode = InteractionMode::neutral(),
                    KeyAction::ToggleAutoReinforce => self.btn_toggle_auto_reinforce(),
                    KeyAction::FocusBase => self.btn_base(),
                    KeyAction::FocusDrones => self.btn_drones(),
                    KeyAction::ToggleContext => {
                        if self.s.camera.is_drones() { self.btn_base(); } else { self.btn_drones(); }
                    }
                    KeyAction::RecenterActive => {
                        if self.s.camera.is_drones() { self.btn_drones(); } else { self.btn_base(); }
                    }
                    KeyAction::RecallHome => self.btn_recall_home(),
                }
                prevent_default
            }
        }
    }

    fn select_edit_tool(&mut self, tool: EditTool) {
        self.s.mode = InteractionMode::Edit(tool);
        if self.s.camera.is_drones() {
            self.s.camera.reset_to_base();
        }
    }

    fn apply_brush_point(&mut self, wx: f32, wy: f32, smart_rhombus: bool) -> bool {
        let Some(tool) = self.s.mode.edit_tool() else {
            return false;
        };
        let origin = self.s.my_render_origin();
        let slot = tool.slot_at_world(wx, wy, smart_rhombus, origin, &self.s.pred.base, &self.s.balance);
        if !self.s.gesture.mark_brush_slot(slot) {
            return false;
        }
        let is_teleporting = self.s.pred.is_teleporting();
        let ok = tools::apply_edit(
            tool,
            slot,
            &mut self.s.pred.base,
            &mut self.s.pred.economy,
            is_teleporting,
            &mut self.s.net,
            &self.s.balance,
        );
        if ok {
            if tool == EditTool::Upgrade && slot == tactics::hq_slot() {
                tactics::on_hq_upgraded(&mut self.s);
            }
            if matches!(tool, EditTool::Build(BuildingKind::Barracks | BuildingKind::Turret)) {
                tactics::show_building_mode_toast(&mut self.s, slot);
            }
            tactics::maybe_show_unlock_hint(&mut self.s, slot, tool);
        }
        ok
    }
}
