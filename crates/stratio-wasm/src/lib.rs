//! Браузерный WASM-мост Stratio (`stratio-wasm`) — тонкий фасад `ClientApp`.
//! Опирается на docs/client_and_controls.md §1–§5: делегирует рендер-DTO в `views`,
//! строительные инструменты в `tools`, управление отрядом/Казармой в `squad` и сеть в `net`.

mod camera;
mod input;
mod net;
mod squad;
mod tools;
mod views;

use stratio_core::BalanceConfig;
use stratio_core::building::{self, BaseGrid, BuildingKind};
use stratio_core::drone::SquadTarget;
use stratio_core::economy::EconomyState;
use wasm_bindgen::prelude::wasm_bindgen;

use camera::{Camera, CameraContext};
use input::{BrushState, DoubleTapDetector, HotkeyAction, HotkeyState, PointerTracker};
use net::NetClient;
use squad::SquadState;
use tools::ActiveTool;

pub use views::{ArenaConfig, BuildingView, CameraView, HexSnap, TacticalUiState};

/// Верхний предел шага времени `dt` одного кадра (`100` мс по docs/client_and_controls.md §1).
const MAX_FRAME_DT_SEC: f32 = 0.1;
/// Максимальный шаг интерполяции свайпа в долях `hex_size` (`< 0.5`, чтобы не перепрыгивать слоты).
const BRUSH_STEP_HEX_MULT: f32 = 0.45;
/// Битовые флаги возврата `pointer_move`: `1` — изменилась камера, `2` — изменилась база.
const MOVE_CAMERA_CHANGED: u8 = 1;
const MOVE_BASE_CHANGED: u8 = 2;

/// Главный контроллер состояния браузерного клиента (аналог корневого контроллера в Dart).
#[wasm_bindgen]
pub struct ClientApp {
    balance: BalanceConfig,
    base: BaseGrid,
    base_origin: (f32, f32),
    economy: EconomyState,
    active_tool: ActiveTool,
    camera: Camera,
    pointer: PointerTracker,
    brush: BrushState,
    hotkeys: HotkeyState,
    double_tap: DoubleTapDetector,
    net: NetClient,
    squad: SquadState,
    last_cursor: Option<(f32, f32)>,
    last_down_is_touch: bool,
    last_down_button: i16,
}

#[wasm_bindgen]
impl ClientApp {
    /// Создаёт клиент: 1 раз парсит `BalanceConfig::embedded()` и ставит камеру `База` на `(0, 0)`.
    #[wasm_bindgen(constructor)]
    pub fn new(view_w: f32, view_h: f32) -> Self {
        let balance = BalanceConfig::embedded();
        let base = BaseGrid::new(&balance);
        let economy = EconomyState::new(&balance);
        Self {
            balance,
            base,
            base_origin: (0.0, 0.0),
            economy,
            active_tool: ActiveTool::Build(BuildingKind::Generator),
            camera: Camera::new(view_w, view_h),
            pointer: PointerTracker::new(),
            brush: BrushState::new(),
            hotkeys: HotkeyState::new(),
            double_tap: DoubleTapDetector::new(),
            net: NetClient::new(),
            squad: SquadState::new(),
            last_cursor: None,
            last_down_is_touch: false,
            last_down_button: 0,
        }
    }

    // --- Сеть (`net.rs`) ---

    pub fn enable_online(&mut self, nickname: &str) {
        self.net.start_online(nickname);
    }

    pub fn take_outgoing(&mut self) -> Option<Vec<u8>> {
        self.net.take_outgoing()
    }

    pub fn build_ping_packet(&self, now_ms: u32) -> Vec<u8> {
        NetClient::build_ping(now_ms)
    }

    pub fn on_server_packet(&mut self, bytes: &[u8], now_ms: u32) -> bool {
        let changed = self.net.on_server_packet(
            bytes,
            now_ms,
            &mut self.base,
            &mut self.economy,
            &mut self.base_origin,
            &mut self.squad.auto_reinforce,
            &mut self.squad.target,
            &mut self.camera,
            &self.balance,
        );
        if matches!(self.squad.target, SquadTarget::None)
            && self.camera.context() == CameraContext::Drones
        {
            self.camera.set_context(CameraContext::Base);
        }
        changed
    }

    pub fn rtt_ms(&self) -> i32 {
        self.net.rtt_ms()
    }

    pub fn take_last_error(&mut self) -> Option<String> {
        self.net.take_last_error()
    }

    pub fn on_disconnect(&mut self) {
        self.net.on_disconnect();
    }

    // --- Данные для рендера PixiJS и UI (`views.rs`) ---

    pub fn arena_config(&self) -> ArenaConfig {
        views::build_arena_config(
            self.base_origin,
            &self.base,
            self.vision_radius(),
            &self.balance,
        )
    }

    pub fn open_hex_centers(&self) -> Vec<f32> {
        views::build_open_hex_centers(self.base_origin, &self.base, &self.balance)
    }

    pub fn buildings(&self) -> Vec<BuildingView> {
        views::build_buildings(self.base_origin, &self.base, &self.net, &self.balance)
    }

    pub fn unit_hex_vertices(&self) -> Vec<f32> {
        views::build_unit_hex_vertices()
    }

    pub fn unit_rhombus_vertices(&self, sector: u8) -> Vec<f32> {
        views::build_unit_rhombus_vertices(sector)
    }

    pub fn camera_view(&self) -> CameraView {
        views::build_camera_view(&self.camera)
    }

    pub fn drones(&self) -> Vec<f32> {
        views::build_drones(&self.squad, &self.net)
    }

    pub fn squad_target_arc(&self) -> Vec<f32> {
        views::build_squad_target_arc(self.base_origin, self.squad.target)
    }

    pub fn ui_state(&self) -> TacticalUiState {
        views::build_ui_state(
            &self.camera,
            &self.base,
            &self.economy,
            &self.squad,
            &self.net,
        )
    }

    pub fn hover_hex(&self) -> Option<HexSnap> {
        views::build_hover_hex(
            self.active_tool,
            self.last_cursor,
            &self.camera,
            self.base_origin,
            &self.base,
            &self.economy,
            &self.balance,
        )
    }

    // --- 4 тактические кнопки и панель Казармы (`squad.rs`) ---

    pub fn btn_base(&mut self) {
        if let SquadTarget::Point { x, y } = self.squad.target
            && SquadState::is_inside_dock(x, y, self.base_origin, &self.base, &self.balance)
        {
            self.btn_recall_home();
            return;
        }
        self.camera.reset_to_base();
    }

    pub fn btn_drones(&mut self) {
        if let SquadTarget::Point { x, y } = self.squad.target {
            self.active_tool = ActiveTool::None;
            self.camera.set_context(CameraContext::Drones);
            self.camera.focus_point(x, y);
        }
    }

    pub fn btn_toggle_auto_reinforce(&mut self) {
        self.squad.toggle_auto_reinforce(&mut self.net);
    }

    pub fn btn_recall_home(&mut self) {
        self.squad.recall_home(&mut self.net, &mut self.camera);
    }

    pub fn toggle_selected_barracks_pause(&mut self) -> bool {
        self.squad
            .toggle_selected_barracks_pause(&mut self.base, &mut self.net, &self.balance)
    }

    pub fn cycle_selected_barracks_drone(&mut self) -> bool {
        self.squad
            .cycle_selected_barracks_drone(&mut self.base, &mut self.net, &self.balance)
    }

    // --- Камера, указатели, клавиатура и покадровый тик ---

    pub fn resize(&mut self, view_w: f32, view_h: f32) {
        self.camera.set_viewport(view_w, view_h);
    }

    pub fn zoom_at(&mut self, screen_x: f32, screen_y: f32, factor: f32) {
        self.last_cursor = Some((screen_x, screen_y));
        let circles = self.squad.vision_circles(
            self.base_origin,
            self.vision_radius(),
            &self.net,
            &self.balance,
        );
        self.camera.zoom_at(screen_x, screen_y, factor, &circles);
    }

    pub fn pointer_down(
        &mut self,
        pointer_id: i32,
        screen_x: f32,
        screen_y: f32,
        pointer_type: &str,
        button: i16,
    ) -> bool {
        self.last_cursor = Some((screen_x, screen_y));
        self.last_down_is_touch = pointer_type == "touch";
        self.last_down_button = button;
        self.pointer
            .on_down(pointer_id, screen_x, screen_y, pointer_type);

        if self.pointer.active_count() > 1 || button != 0 || self.active_tool == ActiveTool::None {
            self.brush.cancel();
            if self.pointer.active_count() > 1 {
                self.double_tap.clear();
            }
            return false;
        }

        let (wx, wy) = self.camera.screen_to_world(screen_x, screen_y);
        if !tools::is_inside_base_buffer(wx, wy, self.base_origin, &self.base, &self.balance) {
            return false;
        }

        self.brush.start(pointer_id, wx, wy);
        tools::apply_at_world(
            self.active_tool,
            wx,
            wy,
            true,
            self.base_origin,
            &mut self.base,
            &mut self.economy,
            &mut self.brush,
            &mut self.net,
            &self.balance,
        )
    }

    pub fn pointer_move(&mut self, pointer_id: i32, screen_x: f32, screen_y: f32) -> u8 {
        self.last_cursor = Some((screen_x, screen_y));

        if self.pointer.active_count() == 1 && self.brush.is_active_for(pointer_id) {
            let (wx, wy) = self.camera.screen_to_world(screen_x, screen_y);
            let max_step = self.balance.world.hex_size * BRUSH_STEP_HEX_MULT;
            let mut base_changed = false;
            for (px, py) in self.brush.sample_segment(wx, wy, max_step) {
                if tools::apply_at_world(
                    self.active_tool,
                    px,
                    py,
                    false,
                    self.base_origin,
                    &mut self.base,
                    &mut self.economy,
                    &mut self.brush,
                    &mut self.net,
                    &self.balance,
                ) {
                    base_changed = true;
                }
            }
            return if base_changed { MOVE_BASE_CHANGED } else { 0 };
        }

        let circles = self.squad.vision_circles(
            self.base_origin,
            self.vision_radius(),
            &self.net,
            &self.balance,
        );
        let moved = self
            .pointer
            .on_move(pointer_id, screen_x, screen_y, &mut self.camera, &circles);
        if moved {
            self.double_tap.clear();
            MOVE_CAMERA_CHANGED
        } else {
            0
        }
    }

    pub fn pointer_up(&mut self, pointer_id: i32, now_ms: f64) -> bool {
        let was_brush = self.brush.finish_if(pointer_id);
        let click_pos = self.pointer.on_up(pointer_id);
        let Some((sx, sy)) = click_pos.filter(|_| !was_brush) else {
            return false;
        };

        if self.active_tool != ActiveTool::None {
            self.active_tool = ActiveTool::None;
            return false;
        }
        if self.last_down_button != 0 {
            return false;
        }

        let (wx, wy) = self.camera.screen_to_world(sx, sy);
        let inside_dock =
            SquadState::is_inside_dock(wx, wy, self.base_origin, &self.base, &self.balance);

        if self.camera.context() == CameraContext::Drones {
            if inside_dock {
                self.btn_recall_home();
            } else {
                self.squad
                    .issue_order(wx, wy, &mut self.net, &mut self.camera);
            }
            return true;
        }

        if self.last_down_is_touch {
            if !inside_dock && self.double_tap.record_touch_tap(now_ms, sx, sy) {
                self.squad.selected_barracks = None;
                self.squad
                    .issue_order(wx, wy, &mut self.net, &mut self.camera);
                return true;
            }
            self.squad
                .try_select_barracks_at(wx, wy, self.base_origin, &self.base, &self.balance);
            return false;
        }

        if inside_dock {
            self.squad
                .try_select_barracks_at(wx, wy, self.base_origin, &self.base, &self.balance);
            false
        } else {
            self.squad.selected_barracks = None;
            self.squad
                .issue_order(wx, wy, &mut self.net, &mut self.camera);
            true
        }
    }

    pub fn pointer_cancel(&mut self, pointer_id: i32) {
        self.brush.finish_if(pointer_id);
        self.pointer.on_cancel(pointer_id);
    }

    pub fn pointer_leave(&mut self) {
        self.last_cursor = None;
    }

    pub fn key_down(&mut self, code: &str) -> bool {
        match code {
            "Digit1" => self.select_tool(ActiveTool::Build(BuildingKind::Generator)),
            "Digit2" => self.select_tool(ActiveTool::Build(BuildingKind::Turret)),
            "Digit3" => self.select_tool(ActiveTool::Build(BuildingKind::Barracks)),
            "Digit4" => self.select_tool(ActiveTool::Build(BuildingKind::Node)),
            "Digit5" => self.select_tool(ActiveTool::Build(BuildingKind::Engine)),
            "KeyU" => self.select_tool(ActiveTool::Upgrade),
            "KeyR" => self.select_tool(ActiveTool::Repair),
            "KeyX" => self.select_tool(ActiveTool::Sell),
            "Escape" => {
                self.active_tool = ActiveTool::None;
                self.squad.selected_barracks = None;
                false
            }
            _ => {
                let action = self.hotkeys.on_key_down(code);
                self.handle_hotkey_action(action)
            }
        }
    }

    pub fn key_up(&mut self, code: &str) {
        self.hotkeys.on_key_up(code);
    }

    pub fn clear_keys(&mut self) {
        self.hotkeys.clear();
    }

    pub fn tick_frame(&mut self, dt_sec: f32) -> bool {
        let dt = dt_sec.clamp(0.0, MAX_FRAME_DT_SEC);
        if !self.net.is_online() {
            self.economy.step_income(&self.base, &self.balance, dt);
            building::step_repairs(&mut self.base, dt);
            building::step_ruins(&mut self.base, dt);
            self.squad.step_offline(
                self.base_origin,
                &mut self.base,
                &mut self.economy,
                &mut self.camera,
                dt,
                &self.balance,
            );
        }

        if let Some((dir_x, dir_y)) = self.hotkeys.move_direction() {
            let step = self.balance.world.camera_wasd_speed * dt;
            let circles = self.squad.vision_circles(
                self.base_origin,
                self.vision_radius(),
                &self.net,
                &self.balance,
            );
            self.camera
                .pan_by_screen(-dir_x * step, -dir_y * step, &circles);
            return true;
        }

        if self.camera.context() == CameraContext::Drones
            && self.pointer.active_count() == 0
            && let SquadTarget::Point { x, y } = self.squad.target
        {
            return self.camera.follow_target(x, y);
        }
        false
    }

    fn select_tool(&mut self, tool: ActiveTool) -> bool {
        self.active_tool = tool;
        self.squad.selected_barracks = None;
        if self.camera.context() == CameraContext::Drones {
            self.camera.reset_to_base();
            true
        } else {
            false
        }
    }

    fn handle_hotkey_action(&mut self, action: HotkeyAction) -> bool {
        match action {
            HotkeyAction::None => false,
            HotkeyAction::PreventDefault => true,
            HotkeyAction::FocusBase => {
                self.btn_base();
                true
            }
            HotkeyAction::FocusDrones => {
                self.btn_drones();
                true
            }
            HotkeyAction::ToggleContext => {
                if self.camera.context() == CameraContext::Base {
                    self.btn_drones();
                } else {
                    self.btn_base();
                }
                true
            }
            HotkeyAction::CenterCurrent => {
                if self.camera.context() == CameraContext::Drones {
                    self.btn_drones();
                } else {
                    self.btn_base();
                }
                true
            }
            HotkeyAction::ToggleAutoReinforce => {
                self.btn_toggle_auto_reinforce();
                false
            }
            HotkeyAction::RecallHome => {
                self.btn_recall_home();
                true
            }
        }
    }

    fn vision_radius(&self) -> f32 {
        self.balance.world.zone_base_radius + self.balance.world.base_vision_extra
    }
}
