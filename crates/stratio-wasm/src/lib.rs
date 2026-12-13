//! Браузерный WASM-мост Stratio (`stratio-wasm`) — тонкий фасад `ClientApp`.
//! Всегда работает поверх игровой ноды `stratio-game` (без оффлайн-песочницы),
//! делегируя логику в `views`, `tools`, `squad`, `camera`, `input` и `net`.

mod camera;
mod input;
mod net;
mod squad;
mod tools;
mod views;

use stratio_core::BalanceConfig;
use stratio_core::building::{BaseGrid, BuildingKind};
use stratio_core::drone::SquadTarget;
use stratio_core::economy::EconomyState;
use stratio_core::movement;
use wasm_bindgen::prelude::wasm_bindgen;

use camera::{Camera, CameraContext};
use input::{BrushState, DoubleTapDetector, HotkeyAction, HotkeyState, PointerTracker};
use net::NetClient;
use squad::SquadState;
use tools::ActiveTool;

pub use views::{ArenaConfig, BuildingView, CameraView, HexSnap, TacticalUiState};

const MAX_FRAME_DT_SEC: f32 = 0.1;
const BRUSH_STEP_HEX_MULT: f32 = 0.45;
const MOVE_CAMERA_CHANGED: u8 = 1;
const MOVE_BASE_CHANGED: u8 = 2;

/// Главный контроллер состояния браузерного клиента.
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
    #[wasm_bindgen(constructor)]
    pub fn new(view_w: f32, view_h: f32) -> Self {
        let balance = BalanceConfig::embedded();
        let base = BaseGrid::new(&balance);
        let economy = EconomyState::new(&balance);
        let net = NetClient::new(&balance);
        Self {
            balance,
            base,
            base_origin: (0.0, 0.0),
            economy,
            active_tool: ActiveTool::None,
            camera: Camera::new(view_w, view_h),
            pointer: PointerTracker::new(),
            brush: BrushState::new(),
            hotkeys: HotkeyState::new(),
            double_tap: DoubleTapDetector::new(),
            net,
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

    // --- Данные для рендера PixiJS (`views.rs`) ---

    pub fn arena_config(&self) -> ArenaConfig {
        views::build_arena_config(
            self.base_origin,
            &self.base,
            self.base_vision_radius(),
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
        views::build_drones(&self.net)
    }

    pub fn squad_target_arc(&self) -> Vec<f32> {
        views::build_squad_target_arc(self.base_origin, self.squad.target)
    }

    pub fn vision_circles_flat(&self) -> Vec<f32> {
        views::build_vision_circles_flat(
            self.base_origin,
            &self.base,
            &self.squad,
            &self.net,
            &self.balance,
        )
    }

    pub fn shields_flat(&self) -> Vec<f32> {
        views::build_shields_flat(self.base_origin, &self.net, &self.balance)
    }

    pub fn teleport_preview_flat(&self) -> Vec<f32> {
        views::build_teleport_preview_flat(
            self.active_tool,
            self.last_cursor,
            &self.camera,
            self.base_origin,
            &self.base,
            &self.economy,
            &self.squad,
            &self.net,
            &self.balance,
        )
    }

    pub fn minimap_flat(&self) -> Vec<f32> {
        views::build_minimap_flat(self.base_origin, &self.squad, &self.net)
    }

    /// Возвращает все Аттракторы плоским массивом по 6 `f32`:
    /// `[x, y, radius, hp_ratio, telegraph_progress, ring, ...]`.
    /// `telegraph_progress == 0.0` означает активный маяк; `> 0.0` — идёт 20-секундный телеграф.
    pub fn attractors_flat(&self) -> Vec<f32> {
        let total_telegraph = self.balance.pve.attractor.telegraph_sec.max(0.1);
        let attractors = self.net.attractors();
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

    /// Забирает накопленные `HitscanShot` плоским массивом по 6 `f32`:
    /// `[from_x, from_y, to_x, to_y, weapon_type, owner_color, ...]`.
    pub fn take_hitscan_shots_flat(&mut self) -> Vec<f32> {
        let shots = self.net.take_hitscan_shots();
        let mut out = Vec::with_capacity(shots.len() * 6);
        for s in shots {
            out.extend_from_slice(&[
                s.from_x,
                s.from_y,
                s.to_x,
                s.to_y,
                s.weapon_type as f32,
                s.owner_color as f32,
            ]);
        }
        out
    }

    /// Забирает накопленные `MeleeHit` плоским массивом по 2 `f32`: `[drone_id, dir_u8, ...]`.
    pub fn take_melee_hits_flat(&mut self) -> Vec<f32> {
        let hits = self.net.take_melee_hits();
        let mut out = Vec::with_capacity(hits.len() * 2);
        for h in hits {
            out.extend_from_slice(&[h.drone_id as f32, h.dir_u8 as f32]);
        }
        out
    }

    /// Возвращает строки таблицы лидеров матча (`nick\tscore\tkills` через `\n`).
    pub fn leaderboard_text(&self) -> String {
        let mut out = String::new();
        for (i, e) in self.net.leaderboard().iter().enumerate() {
            if i > 0 {
                out.push('\n');
            }
            out.push_str(&format!("{}. {} — {} ({} убийств)", i + 1, e.nickname, e.score, e.kills));
        }
        out
    }

    /// Возвращает текст экрана `GameOver`, если Ядро игрока уничтожено.
    pub fn game_over_text(&self) -> Option<String> {
        self.net.game_over().map(|g| {
            format!(
                "{}\nОчки: {} | Убийств: {} | Модулей: {} | Время: {} с",
                g.reason, g.score, g.kills, g.buildings_destroyed, g.survival_sec
            )
        })
    }

    pub fn ui_state(&self) -> TacticalUiState {
        views::build_ui_state(
            self.active_tool,
            self.last_cursor,
            &self.camera,
            self.base_origin,
            &self.base,
            &self.economy,
            &self.squad,
            &self.net,
            &self.balance,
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

    // --- Тактические кнопки, режимы Казармы/Турели, телепорт и миникарта ---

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

    pub fn btn_teleport_aim(&mut self) {
        self.active_tool = if self.active_tool == ActiveTool::TeleportAim {
            ActiveTool::None
        } else {
            self.squad.selected_building = None;
            ActiveTool::TeleportAim
        };
    }

    /// Выбирает инструмент стройки/редактирования с экранной кнопки (`0..=7`; повторный клик сбрасывает).
    pub fn select_tool_code(&mut self, code: i8) -> bool {
        let target = match code {
            0 => ActiveTool::Build(BuildingKind::Generator),
            1 => ActiveTool::Build(BuildingKind::Turret),
            2 => ActiveTool::Build(BuildingKind::Barracks),
            3 => ActiveTool::Build(BuildingKind::Node),
            4 => ActiveTool::Build(BuildingKind::Engine),
            5 => ActiveTool::Upgrade,
            6 => ActiveTool::Repair,
            7 => ActiveTool::Sell,
            _ => ActiveTool::None,
        };
        if self.active_tool == target {
            self.active_tool = ActiveTool::None;
            false
        } else {
            self.select_tool(target)
        }
    }

    pub fn toggle_selected_barracks_pause(&mut self) -> bool {
        self.squad
            .toggle_selected_barracks_pause(&mut self.base, &mut self.net, &self.balance)
    }

    pub fn cycle_selected_barracks_drone(&mut self) -> bool {
        self.squad
            .cycle_selected_barracks_drone(&mut self.base, &mut self.net, &self.balance)
    }

    pub fn set_selected_turret_mode(&mut self, mode: u8) -> bool {
        self.squad
            .set_selected_turret_mode(mode, &mut self.base, &mut self.net, &self.balance)
    }

    /// Быстрый фокус по клику на миникарте: переключается к ближайшей своей точке (`База`/`Дроны`).
    pub fn focus_minimap_world(&mut self, world_x: f32, world_y: f32) {
        if let SquadTarget::Point { x, y } = self.squad.target {
            let d_base = (world_x - self.base_origin.0).hypot(world_y - self.base_origin.1);
            let d_squad = (world_x - x).hypot(world_y - y);
            if d_squad < d_base {
                self.btn_drones();
                return;
            }
        }
        self.btn_base();
    }

    // --- Камера, указатели, клавиатура и покадровый тик ---

    pub fn resize(&mut self, view_w: f32, view_h: f32) {
        self.camera.set_viewport(view_w, view_h);
    }

    pub fn zoom_at(&mut self, screen_x: f32, screen_y: f32, factor: f32) {
        self.last_cursor = Some((screen_x, screen_y));
        let circles = self
            .squad
            .vision_circles(self.base_origin, &self.base, &self.net, &self.balance);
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

        if self.pointer.active_count() > 1
            || button != 0
            || self.active_tool == ActiveTool::None
            || self.active_tool == ActiveTool::TeleportAim
        {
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

        let circles = self
            .squad
            .vision_circles(self.base_origin, &self.base, &self.net, &self.balance);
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

        let (wx, wy) = self.camera.screen_to_world(sx, sy);

        // Режим `TeleportAim`: ЛКМ/тап запускает Гиперпрыжок (если точка валидна), ПКМ отменяет.
        if self.active_tool == ActiveTool::TeleportAim {
            if self.last_down_button == 0
                && self.squad.can_teleport_preview(
                    wx,
                    wy,
                    self.base_origin,
                    &self.base,
                    self.economy.energy,
                    &self.net,
                    &self.balance,
                )
            {
                self.net.send_base_teleport(wx, wy);
                self.active_tool = ActiveTool::None;
                return true;
            }
            self.active_tool = ActiveTool::None;
            return false;
        }

        if self.active_tool != ActiveTool::None {
            self.active_tool = ActiveTool::None;
            return false;
        }

        // Короткий ПКМ на ПК: по врагу — ручной фокус `SetFocus`, по пустоте — движение базы `BaseMove`.
        if self.last_down_button == 2 {
            if let Some((enemy_id, slot)) =
                squad::find_enemy_building_at(wx, wy, &self.net, &self.balance)
            {
                self.net.send_set_focus(enemy_id, slot);
            } else {
                self.net.send_base_move(wx, wy);
            }
            return true;
        }
        if self.last_down_button != 0 {
            return false;
        }

        let inside_dock =
            SquadState::is_inside_dock(wx, wy, self.base_origin, &self.base, &self.balance);

        if self.camera.context() == CameraContext::Drones {
            if inside_dock {
                self.btn_recall_home();
            } else {
                self.squad
                    .issue_order(wx, wy, &mut self.net, &mut self.camera, &self.balance);
            }
            return true;
        }

        if self.last_down_is_touch {
            if !inside_dock && self.double_tap.record_touch_tap(now_ms, sx, sy) {
                self.squad.selected_building = None;
                self.squad
                    .issue_order(wx, wy, &mut self.net, &mut self.camera, &self.balance);
                return true;
            }
            self.squad
                .try_select_module_at(wx, wy, self.base_origin, &self.base, &self.balance);
            return false;
        }

        if inside_dock {
            self.squad
                .try_select_module_at(wx, wy, self.base_origin, &self.base, &self.balance);
            false
        } else {
            self.squad.selected_building = None;
            self.squad
                .issue_order(wx, wy, &mut self.net, &mut self.camera, &self.balance);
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
            "KeyT" => {
                self.btn_teleport_aim();
                false
            }
            "Escape" => {
                self.active_tool = ActiveTool::None;
                self.squad.selected_building = None;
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

        if let Some((dir_x, dir_y)) = self.hotkeys.move_direction() {
            let step = self.balance.world.camera_wasd_speed * dt;
            let circles = self
                .squad
                .vision_circles(self.base_origin, &self.base, &self.net, &self.balance);
            self.camera
                .pan_by_screen(-dir_x * step, -dir_y * step, &circles);
            return true;
        }

        if self.camera.step_follow_transfer(dt) {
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
        self.squad.selected_building = None;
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

    fn base_vision_radius(&self) -> f32 {
        let w = &self.balance.world;
        let turret_bonus =
            (self.base.count_kind(BuildingKind::Turret) as f32 * w.turret_vision_per_turret)
                .min(w.turret_vision_cap);
        movement::zone_radius(self.base.hq_level(), &self.balance)
            + w.base_vision_extra
            + turret_bonus
    }
}
