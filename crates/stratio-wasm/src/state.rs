//! Хранилище клиентского состояния браузерного WASM (`ClientState`).
//! Выделено в отдельный файл-контейнер, чтобы `tactics`, `views`, `hud_view` и `lib`
//! работали с единым состоянием без циклических связей.

use stratio_core::BalanceConfig;
use stratio_core::building::BaseGrid;
use stratio_core::economy::EconomyState;
use stratio_core::vision::VisionArea;

use crate::camera::Camera;
use crate::input::{ControlsState, GestureTracker};
use crate::net::NetClient;
use crate::smoothing::VisualSmoother;
use crate::tactics;
use crate::tools::InteractionMode;

/// Единое состояние браузерного клиента.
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
    pub controls: ControlsState,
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
        let arena_radius = balance.world.map_radius;
        let mut s = Self {
            balance,
            base,
            base_origin: (0.0, 0.0),
            economy,
            mode: InteractionMode::neutral(),
            camera: Camera::new(view_w, view_h, arena_radius),
            net,
            squad_target: None,
            base_route_target: None,
            auto_reinforce: true,
            last_cursor: None,
            vision_cache: Vec::new(),
            gesture: GestureTracker::new(),
            controls: ControlsState::new(),
            smoother: VisualSmoother::default(),
            toast: None,
            fps: 60.0,
        };
        tactics::rebuild_vision_cache(&mut s);
        s
    }

    /// Полностью очищает состояние матча, включая активные жесты, зажатые клавиши и курсор.
    pub fn reset_match(&mut self) {
        self.base = BaseGrid::new(&self.balance);
        self.economy = EconomyState::new(&self.balance);
        self.base_origin = (0.0, 0.0);
        self.mode = InteractionMode::neutral();
        self.squad_target = None;
        self.base_route_target = None;
        self.auto_reinforce = true;
        self.last_cursor = None;
        self.gesture.clear();
        self.controls.clear();
        self.smoother.clear();
        self.toast = None;
        self.camera.set_base_origin((0.0, 0.0), true);
        tactics::rebuild_vision_cache(self);
    }

    pub fn my_render_origin(&self) -> (f32, f32) {
        self.net
            .my_player_id()
            .map_or(self.base_origin, |id| self.smoother.base_pos(id, self.base_origin))
    }
}
