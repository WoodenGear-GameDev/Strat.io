//! Хранилище клиентского состояния браузерного WASM (`ClientState`).
//! Выделено в отдельный файл-контейнер, чтобы `tactics`, `views`, `hud_view` и `lib`
//! работали с единым состоянием `pred: PredictedState` без циклических связей.

use stratio_core::BalanceConfig;
use stratio_core::vision::VisionArea;
use stratio_types::SlotId;

use crate::camera::Camera;
use crate::input::{ControlsState, GestureTracker};
use crate::net::{NetClient, PredictedState};
use crate::smoothing::VisualSmoother;
use crate::tactics;
use crate::tools::InteractionMode;

/// Кратковременное не-ошибочное уведомление при переключении режима здания (Казарма / Турель).
pub struct ModeToastState {
    pub slot: SlotId,
    pub title: String,
    pub energy_cost: f32,
    pub unit: &'static str,
    pub remaining_sec: f32,
}

/// Одноразовая верхняя плашка-подсказка (открытие модуля или предупреждение Гиперпрыжка).
pub struct UnlockHintState {
    pub text: String,
    pub is_warp: bool,
    pub remaining_sec: f32,
}

/// Единое состояние браузерного клиента.
pub struct ClientState {
    pub balance: BalanceConfig,
    pub pred: PredictedState,
    pub mode: InteractionMode,
    pub camera: Camera,
    pub net: NetClient,
    pub last_cursor: Option<(f32, f32)>,
    pub last_input_is_touch: bool,
    pub pending_haptic: bool,
    pub seen_unlock_hints: u8,
    pub unlock_hint: Option<UnlockHintState>,
    pub sent_teleport_aim: bool,
    pub vision_cache: Vec<VisionArea>,
    /// Длина префикса `vision_cache` только от своей базы и дронов (без подсветки маяков, как на сервере для ТП).
    pub player_vision_len: usize,
    pub gesture: GestureTracker,
    pub controls: ControlsState,
    pub smoother: VisualSmoother,
    pub toast: Option<(String, f32)>,
    /// По одному перезаписываемому слоту на тип здания: `[0]` — Турель, `[1]` — Казарма.
    pub mode_toasts: [Option<ModeToastState>; 2],
    pub fps: f32,
}

impl ClientState {
    pub fn new(view_w: f32, view_h: f32) -> Self {
        let balance = BalanceConfig::embedded();
        let pred = PredictedState::new(&balance);
        let net = NetClient::new(&balance);
        let arena_radius = balance.world.map_radius;
        let mut s = Self {
            balance,
            pred,
            mode: InteractionMode::neutral(),
            camera: Camera::new(view_w, view_h, arena_radius),
            net,
            last_cursor: None,
            last_input_is_touch: false,
            pending_haptic: false,
            seen_unlock_hints: 0,
            unlock_hint: None,
            sent_teleport_aim: false,
            vision_cache: Vec::new(),
            player_vision_len: 0,
            gesture: GestureTracker::new(),
            controls: ControlsState::new(),
            smoother: VisualSmoother::default(),
            toast: None,
            mode_toasts: [None, None],
            fps: 60.0,
        };
        tactics::rebuild_vision_cache(&mut s);
        s
    }

    /// Полностью очищает состояние матча, включая активные жесты, зажатые клавиши и курсор.
    pub fn reset_match(&mut self) {
        self.pred = PredictedState::new(&self.balance);
        self.mode = InteractionMode::neutral();
        self.last_cursor = None;
        self.last_input_is_touch = false;
        self.pending_haptic = false;
        self.seen_unlock_hints = 0;
        self.unlock_hint = None;
        self.sent_teleport_aim = false;
        self.gesture.clear();
        self.controls.clear();
        self.smoother.clear();
        self.toast = None;
        self.mode_toasts = [None, None];
        self.camera.set_base_origin((0.0, 0.0), true);
        tactics::rebuild_vision_cache(self);
    }

    pub fn my_render_origin(&self) -> (f32, f32) {
        self.net
            .my_player_id()
            .map_or(self.pred.base_origin, |id| self.smoother.base_pos(id, self.pred.base_origin))
    }

    /// Собственный обзор игрока (база + Узлы + свои дроны) без кругов подсветки Аттракторов.
    pub fn player_vision(&self) -> &[VisionArea] {
        &self.vision_cache[..self.player_vision_len.min(self.vision_cache.len())]
    }
}
