//! Браузерный WASM-мост Stratio (`stratio-wasm`): контроллер `ClientApp` без лишней прокси-прослойки.
//! Делегирует рендер-DTO в `views`, тактику в `tactics`, 60 FPS сглаживание в `smoothing`, сеть в `net`.

mod arena_view;
mod camera;
mod hud_view;
mod input;
mod net;
mod smoothing;
mod tactics;
mod tools;
mod views;

use serde::Serialize;
use stratio_core::building::BuildingKind;
use stratio_protocol::ClientMsg;
use wasm_bindgen::JsValue;
use wasm_bindgen::prelude::wasm_bindgen;

use input::MoveOutcome;
use net::NetClient;
use smoothing::SyncInput;
use tactics::ClientState;
use tools::{EditTool, InteractionMode};

const MAX_FRAME_DT_SEC: f32 = 0.1;
const BRUSH_STEP_HEX_MULT: f32 = 0.45;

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

    pub fn enable_online(&mut self, nickname: &str) {
        self.s.reset_match();
        self.s.net.start_online(nickname);
    }

    pub fn on_disconnect(&mut self) {
        self.s.reset_match();
        self.s.net.on_disconnect();
    }

    pub fn take_outgoing(&mut self) -> Option<Vec<u8>> {
        self.s.net.take_outgoing()
    }

    pub fn build_ping_packet(&self, now_ms: u32) -> Vec<u8> {
        NetClient::build_ping(now_ms)
    }

    pub fn rtt_ms(&self) -> i32 {
        self.s.net.rtt_ms.map_or(-1, |ms| ms as i32)
    }

    pub fn take_last_error(&mut self) -> Option<String> {
        self.s.net.last_error.take()
    }

    /// Возвращает все Аттракторы плоским массивом по 6 `f32`:
    /// `[x, y, radius, hp_ratio, telegraph_progress, ring, ...]`.
    /// `telegraph_progress == 0.0` означает активный маяк; `> 0.0` — идёт 20-секундный телеграф.
    pub fn attractors_flat(&self) -> Vec<f32> {
        let total_telegraph = self.s.balance.pve.attractor.telegraph_sec.max(0.1);
        let attractors = &self.s.net.data.attractors;
        let mut out = Vec::with_capacity(attractors.len() * 6);
        for a in attractors {
            let hp_ratio = (a.hp / a.max_hp.max(1.0)).clamp(0.0, 1.0);
            let telegraph_progress = if a.telegraph_remaining_sec > 0.0 {
                (1.0 - a.telegraph_remaining_sec / total_telegraph).clamp(0.01, 1.0)
            } else {
                0.0
            };
            out.extend_from_slice(&[
                a.x,
                a.y,
                a.radius,
                hp_ratio,
                telegraph_progress,
                a.ring as f32,
            ]);
        }
        out
    }

    pub fn on_server_packet(&mut self, bytes: &[u8], now_ms: u32) -> bool {
        let out = self.s.net.on_server_packet(
            bytes,
            now_ms,
            &mut self.s.base,
            &mut self.s.economy,
            &mut self.s.base_origin,
            &self.s.balance,
        );
        if let Some(err) = self.s.net.last_error.clone() {
            tactics::show_toast(&mut self.s, err);
        }
        if let Some((auto_reinforce, squad_target)) = out.squad_update {
            let prev_target = self.s.squad_target;
            self.s.auto_reinforce = auto_reinforce;
            self.s.squad_target = squad_target;
            // Единственный источник правды для `squad_target` — серверный `Snapshot`.
            match (prev_target, squad_target) {
                (None, Some(_)) => self.s.camera.focus_drones(),
                (Some((px, py)), Some((nx, ny))) if (nx - px).hypot(ny - py) > 20.0 => {
                    self.s.camera.focus_drones();
                }
                (_, None) if self.s.camera.is_drones() => self.s.camera.reset_to_base(),
                _ => {}
            }
        }
        if out.changed {
            self.s.camera.set_base_origin(self.s.base_origin, out.recenter_camera);
            if out.base_jumped {
                self.s.camera.start_transfer_to_base();
                self.s.base_route_target = None;
            }
            if let Some((tx, ty)) = self.s.base_route_target
                && (tx - self.s.base_origin.0).hypot(ty - self.s.base_origin.1) < 18.0
            {
                self.s.base_route_target = None;
            }
            if let InteractionMode::Neutral { selected: Some(slot) } = self.s.mode
                && !self.s.base.has_building(slot)
            {
                self.s.mode = InteractionMode::neutral();
            }
            if self.s.mode.is_teleport_mode() && self.s.net.is_teleport_busy() {
                self.s.mode = InteractionMode::neutral();
            }
            self.s.smoother.sync(SyncInput {
                my_id: self.s.net.my_player_id(),
                my_origin: self.s.base_origin,
                my_base: &self.s.base,
                other_bases: &self.s.net.data.other_bases,
                drones: &self.s.net.data.drones,
                shots: &self.s.net.data.hitscan_shots,
                hex_size: self.s.balance.world.hex_size,
            });
        }
        out.changed
    }

    // --- Данные рендера и HUD ---

    pub fn arena_config(&self) -> JsValue { to_js(&views::arena_config(&self.s)) }
    pub fn minimap(&self) -> JsValue { to_js(&views::minimap(&self.s)) }
    pub fn ui_state(&self) -> JsValue { to_js(&hud_view::build_ui_state(&self.s)) }
    pub fn unit_hex_vertices(&self) -> Vec<f32> { views::unit_hex_vertices() }
    pub fn unit_rhombus_vertices(&self, sector: u8) -> Vec<f32> { views::unit_rhombus_vertices(sector) }
    pub fn squad_target_arc(&self) -> Vec<f32> { views::squad_target_arc(&self.s) }
    pub fn base_route_arc(&self) -> Vec<f32> { views::base_route_arc(&self.s) }
    pub fn vision_circles_flat(&self) -> Vec<f32> { views::vision_circles_flat(&self.s) }

    /// Покадровый шаг (60–144 FPS): сглаживание, камера, и единый `FrameView` для PixiJS.
    pub fn step_frame(&mut self, dt_sec: f32) -> JsValue {
        let dt = dt_sec.clamp(0.0, MAX_FRAME_DT_SEC);
        tactics::step_hud_timers(&mut self.s, dt);
        self.s.smoother.step(
            dt,
            self.s.net.my_player_id(),
            self.s.base_origin,
            &self.s.net.data.other_bases,
            &self.s.net.data.drones,
        );
        tactics::rebuild_vision_cache(&mut self.s);

        if let Some((dx, dy)) = self.s.hotkeys.move_direction() {
            let step = self.s.balance.world.camera_wasd_speed * dt;
            self.s.camera.pan_by_screen(-dx * step, -dy * step, &self.s.vision_cache);
        } else {
            self.s.camera.step_follow(
                dt,
                self.s.squad_target,
                !self.s.gesture.has_active(),
                &self.s.vision_cache,
            );
        }

        to_js(&views::frame_view(&mut self.s))
    }

    // --- Тактические кнопки, модули базы и миникарта ---

    pub fn btn_base(&mut self) {
        if let Some((x, y)) = self.s.squad_target
            && tactics::is_inside_dock(&self.s, x, y)
        {
            self.btn_recall_home();
            return;
        }
        self.s.camera.reset_to_base();
    }

    pub fn btn_drones(&mut self) {
        if self.s.squad_target.is_some() {
            self.s.mode = InteractionMode::neutral();
            self.s.camera.focus_drones();
        }
    }

    pub fn btn_toggle_auto_reinforce(&mut self) {
        self.s.auto_reinforce = !self.s.auto_reinforce;
        self.s.net.send(&ClientMsg::SquadSetAutoReinforce { enabled: self.s.auto_reinforce });
    }

    pub fn btn_recall_home(&mut self) {
        self.s.mode = InteractionMode::neutral();
        self.s.net.send(&ClientMsg::SquadRecallHome);
        self.s.camera.reset_to_base();
    }

    pub fn btn_teleport_aim(&mut self) {
        self.s.mode = if self.s.mode.is_teleport_mode() || self.s.net.is_teleport_busy() {
            InteractionMode::neutral()
        } else {
            InteractionMode::TeleportAim
        };
    }

    pub fn confirm_teleport(&mut self) -> bool {
        let InteractionMode::TeleportConfirm { x, y } = self.s.mode else {
            return false;
        };
        let ok = tactics::can_teleport_preview(&self.s, x, y);
        if ok {
            self.s.net.send_base_teleport(x, y);
        }
        self.s.mode = InteractionMode::neutral();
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

    pub fn card_upgrade(&mut self) -> bool {
        self.s.mode.selected_slot().is_some_and(|slot| {
            tactics::apply_to_slot(&mut self.s, slot, EditTool::Upgrade)
        })
    }

    pub fn card_repair(&mut self) -> bool {
        self.s.mode.selected_slot().is_some_and(|slot| {
            tactics::apply_to_slot(&mut self.s, slot, EditTool::Repair)
        })
    }

    pub fn card_sell(&mut self) -> bool {
        self.s.mode.selected_slot().is_some_and(|slot| {
            tactics::apply_to_slot(&mut self.s, slot, EditTool::Sell)
        })
    }

    pub fn select_tool_code(&mut self, code: i8) {
        match EditTool::from_code(code) {
            Some(tool) if self.s.mode != InteractionMode::Edit(tool) => self.select_edit_tool(tool),
            _ => self.s.mode = InteractionMode::neutral(),
        }
    }

    pub fn toggle_selected_barracks_pause(&mut self) -> bool { tactics::toggle_barracks_pause(&mut self.s) }
    pub fn set_selected_barracks_drone(&mut self, kind: u8) -> bool { tactics::set_barracks_drone(&mut self.s, kind) }
    pub fn set_selected_turret_mode(&mut self, mode: u8) -> bool { tactics::set_turret_mode(&mut self.s, mode) }

    pub fn focus_minimap_world(&mut self, wx: f32, wy: f32) {
        if let Some((x, y)) = self.s.squad_target {
            let origin = self.s.my_render_origin();
            if (wx - x).hypot(wy - y) < (wx - origin.0).hypot(wy - origin.1) {
                self.btn_drones();
                return;
            }
        }
        self.btn_base();
    }

    // --- Камера и ввод ---

    pub fn resize(&mut self, view_w: f32, view_h: f32) { self.s.camera.set_viewport(view_w, view_h); }

    pub fn zoom_at(&mut self, sx: f32, sy: f32, factor: f32) {
        self.s.last_cursor = Some((sx, sy));
        self.s.camera.zoom_at(sx, sy, factor, &self.s.vision_cache);
    }

    pub fn pointer_down(&mut self, id: i32, sx: f32, sy: f32, pointer_type: &str, button: i16) -> bool {
        self.s.last_cursor = Some((sx, sy));
        let origin = self.s.my_render_origin();
        let brush_world = if button == 0
            && !self.s.gesture.has_active()
            && self.s.mode.edit_tool().is_some()
        {
            let (wx, wy) = self.s.camera.screen_to_world(sx, sy);
            tools::is_inside_base_buffer(wx, wy, origin, &self.s.base, &self.s.balance)
                .then_some((wx, wy))
        } else {
            None
        };

        if !self.s.gesture.on_down(id, sx, sy, pointer_type == "touch", button, brush_world) {
            if self.s.gesture.is_pinch() {
                self.s.double_tap.clear();
            }
            return false;
        }
        brush_world.is_some_and(|(wx, wy)| self.apply_brush_point(wx, wy, true))
    }

    pub fn pointer_move(&mut self, id: i32, sx: f32, sy: f32) -> bool {
        self.s.last_cursor = Some((sx, sy));
        let max_step = self.s.balance.world.hex_size * BRUSH_STEP_HEX_MULT;
        match self.s.gesture.on_move(id, sx, sy, max_step, &mut self.s.camera, &self.s.vision_cache) {
            MoveOutcome::None => false,
            MoveOutcome::CameraMoved => {
                self.s.double_tap.clear();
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
            InteractionMode::TeleportAim => {
                if tap.button == 0 && tactics::can_teleport_preview(&self.s, wx, wy) {
                    if tap.is_touch {
                        self.s.mode = InteractionMode::TeleportConfirm { x: wx, y: wy };
                    } else {
                        self.s.net.send_base_teleport(wx, wy);
                        self.s.mode = InteractionMode::neutral();
                    }
                    true
                } else {
                    self.s.mode = InteractionMode::neutral();
                    false
                }
            }
            InteractionMode::TeleportConfirm { .. } => {
                if tap.button == 0 && tactics::can_teleport_preview(&self.s, wx, wy) {
                    self.s.mode = InteractionMode::TeleportConfirm { x: wx, y: wy };
                    true
                } else {
                    self.s.mode = InteractionMode::neutral();
                    false
                }
            }
            InteractionMode::Edit(_) => {
                self.s.mode = InteractionMode::neutral();
                true
            }
            InteractionMode::Neutral { .. } => self.handle_neutral_tap(tap, wx, wy, now_ms),
        }
    }

    pub fn pointer_cancel(&mut self, id: i32) { self.s.gesture.on_cancel(id); }
    pub fn pointer_leave(&mut self) { self.s.last_cursor = None; }
    pub fn key_up(&mut self, code: &str) { self.s.hotkeys.set_key(code, false); }
    pub fn clear_keys(&mut self) { self.s.hotkeys.clear(); }

    pub fn key_down(&mut self, code: &str) -> bool {
        match code {
            "Digit1" => self.select_edit_tool(EditTool::Build(BuildingKind::Generator)),
            "Digit2" => self.select_edit_tool(EditTool::Build(BuildingKind::Turret)),
            "Digit3" => self.select_edit_tool(EditTool::Build(BuildingKind::Barracks)),
            "Digit4" => self.select_edit_tool(EditTool::Build(BuildingKind::Node)),
            "Digit5" => self.select_edit_tool(EditTool::Build(BuildingKind::Engine)),
            "KeyU" => self.select_edit_tool(EditTool::Upgrade),
            "KeyR" => self.select_edit_tool(EditTool::Repair),
            "KeyX" => self.select_edit_tool(EditTool::Sell),
            "KeyT" => self.btn_teleport_aim(),
            "Escape" => self.s.mode = InteractionMode::neutral(),
            "KeyF" => self.btn_toggle_auto_reinforce(),
            "KeyQ" | "Backquote" => { self.btn_base(); return true; }
            "KeyE" => { self.btn_drones(); return true; }
            "Tab" => {
                if self.s.camera.is_drones() { self.btn_base(); } else { self.btn_drones(); }
                return true;
            }
            "Space" => {
                if self.s.camera.is_drones() { self.btn_drones(); } else { self.btn_base(); }
                return true;
            }
            "KeyH" => { self.btn_recall_home(); return true; }
            _ => return self.s.hotkeys.set_key(code, true),
        }
        false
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
        let slot = tool.slot_at_world(wx, wy, smart_rhombus, origin, &self.s.base, &self.s.balance);
        if !self.s.gesture.mark_brush_slot(slot) {
            return false;
        }
        let ok = tools::apply_edit(
            tool,
            slot,
            &mut self.s.base,
            &mut self.s.economy,
            &mut self.s.net,
            &self.s.balance,
        );
        if ok {
            tactics::rebuild_vision_cache(&mut self.s);
        }
        ok
    }

    fn handle_neutral_tap(
        &mut self,
        tap: input::gesture::TapEvent,
        wx: f32,
        wy: f32,
        now_ms: f64,
    ) -> bool {
        if tap.button == 2 {
            if let Some((enemy_id, slot)) = tactics::find_enemy_building_at(&self.s, wx, wy) {
                self.s.base_route_target = Some((wx, wy));
                self.s.net.send(&ClientMsg::SetFocus {
                    target_player_id: enemy_id,
                    slot: net::encode_slot(slot),
                });
            } else {
                if self.s.base.count_kind(BuildingKind::Engine) > 0 {
                    self.s.base_route_target = Some((wx, wy));
                }
                self.s.net.send(&ClientMsg::BaseMove { x: wx, y: wy });
            }
            return true;
        }
        if tap.button != 0 {
            return false;
        }

        let inside_dock = tactics::is_inside_dock(&self.s, wx, wy);
        if self.s.camera.is_drones() {
            if inside_dock { self.btn_recall_home(); } else { tactics::issue_squad_order(&mut self.s, wx, wy); }
            return true;
        }
        if tap.is_touch {
            if !inside_dock && self.s.double_tap.record_touch_tap(now_ms, tap.x, tap.y) {
                tactics::issue_squad_order(&mut self.s, wx, wy);
                return true;
            }
            if let Some(slot) = tactics::find_my_building_at(&self.s, wx, wy) {
                let next_mode = InteractionMode::Neutral { selected: Some(slot) };
                let changed = self.s.mode != next_mode;
                self.s.mode = next_mode;
                return changed;
            }
            self.s.mode = InteractionMode::neutral();
            if let Some((enemy_id, slot)) = tactics::find_enemy_building_at(&self.s, wx, wy) {
                self.s.base_route_target = Some((wx, wy));
                self.s.net.send(&ClientMsg::SetFocus {
                    target_player_id: enemy_id,
                    slot: net::encode_slot(slot),
                });
            } else if self.s.base.count_kind(BuildingKind::Engine) > 0 {
                self.s.base_route_target = Some((wx, wy));
                self.s.net.send(&ClientMsg::BaseMove { x: wx, y: wy });
            }
            return true;
        }
        if inside_dock {
            tactics::try_select_module_at(&mut self.s, wx, wy)
        } else {
            tactics::issue_squad_order(&mut self.s, wx, wy);
            true
        }
    }
}

fn to_js<T: Serialize>(value: &T) -> JsValue {
    serde_wasm_bindgen::to_value(value).unwrap_or(JsValue::UNDEFINED)
}
