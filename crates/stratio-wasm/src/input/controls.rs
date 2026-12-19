//! Единый контроллер дискретного ввода (`input/controls.rs`):
//! - детектор двойного тапа (только для `touch`, без задержки одиночного тапа);
//! - состояние зажатых клавиш движения камеры (`WASD` + Стрелки);
//! - таблица разбора горячих клавиш `KeyboardEvent.code -> KeyAction`.
//! Опирается на docs/client_and_controls.md §3 и §5.

use stratio_core::types::BuildingKind;

use crate::tools::EditTool;

/// Максимальный интервал между двумя тапами в миллисекундах (комфортное окно для Android/iOS).
const DOUBLE_TAP_MAX_MS: f64 = 360.0;
/// Максимальное расстояние между двумя тапами в экранных CSS-пикселях.
const DOUBLE_TAP_MAX_DIST_PX: f32 = 38.0;

/// Действие, вызываемое одиночным нажатием горячей клавиши (`keydown`).
#[derive(Clone, Copy)]
pub enum KeyAction {
    SelectTool(EditTool),
    ToggleTeleportAim,
    CancelMode,
    ToggleAutoReinforce,
    FocusBase,
    FocusDrones,
    ToggleContext,
    RecenterActive,
    RecallHome,
}

/// Результат обработки `keydown`: либо тактическое действие, либо флаг `prevent_default` для стрелок.
pub enum KeyDownResult {
    Action { action: KeyAction, prevent_default: bool },
    MoveKey { prevent_default: bool },
}

/// Хранит состояние двойного тапа и 8 зажатых клавиш движения камеры (`WASD` + Стрелки).
#[derive(Default)]
pub struct ControlsState {
    last_tap: Option<(f64, f32, f32)>,
    w: bool,
    a: bool,
    s: bool,
    d: bool,
    up: bool,
    down: bool,
    left: bool,
    right: bool,
}

impl ControlsState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Сбрасывает и зажатые клавиши (на `window.blur` / `reset_match`), и буфер двойного тапа.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Сбрасывает только запомненный тап (при переходе на пан или 2-пальцевый пинч).
    pub fn clear_double_tap(&mut self) {
        self.last_tap = None;
    }

    /// Фиксирует короткий тап пальцем в момент `now_ms` в точке `(screen_x, screen_y)`.
    /// Возвращает `true`, если это второй тап из пары (дабл-тап), и сбрасывает буфер.
    pub fn record_touch_tap(&mut self, now_ms: f64, screen_x: f32, screen_y: f32) -> bool {
        if let Some((prev_ms, prev_x, prev_y)) = self.last_tap {
            let dt = now_ms - prev_ms;
            let dist = (screen_x - prev_x).hypot(screen_y - prev_y);
            if dt >= 0.0 && dt <= DOUBLE_TAP_MAX_MS && dist <= DOUBLE_TAP_MAX_DIST_PX {
                self.last_tap = None;
                return true;
            }
        }
        self.last_tap = Some((now_ms, screen_x, screen_y));
        false
    }

    /// Разбирает `keydown` по `KeyboardEvent.code`: возвращает либо `KeyAction`, либо обновляет WASD/стрелки.
    pub fn on_key_down(&mut self, code: &str) -> KeyDownResult {
        let mapped = match code {
            "Digit1" => Some((KeyAction::SelectTool(EditTool::Build(BuildingKind::Generator)), false)),
            "Digit2" => Some((KeyAction::SelectTool(EditTool::Build(BuildingKind::Turret)), false)),
            "Digit3" => Some((KeyAction::SelectTool(EditTool::Build(BuildingKind::Barracks)), false)),
            "Digit4" => Some((KeyAction::SelectTool(EditTool::Build(BuildingKind::Node)), false)),
            "Digit5" => Some((KeyAction::SelectTool(EditTool::Build(BuildingKind::Engine)), false)),
            "KeyU" => Some((KeyAction::SelectTool(EditTool::Upgrade), false)),
            "KeyR" => Some((KeyAction::SelectTool(EditTool::Repair), false)),
            "KeyX" => Some((KeyAction::SelectTool(EditTool::Sell), false)),
            "KeyT" => Some((KeyAction::ToggleTeleportAim, false)),
            "Escape" => Some((KeyAction::CancelMode, false)),
            "KeyF" => Some((KeyAction::ToggleAutoReinforce, false)),
            "KeyQ" | "Backquote" => Some((KeyAction::FocusBase, true)),
            "KeyE" => Some((KeyAction::FocusDrones, true)),
            "Tab" => Some((KeyAction::ToggleContext, true)),
            "Space" => Some((KeyAction::RecenterActive, true)),
            "KeyH" => Some((KeyAction::RecallHome, true)),
            _ => None,
        };
        if let Some((action, prevent_default)) = mapped {
            return KeyDownResult::Action { action, prevent_default };
        }
        KeyDownResult::MoveKey {
            prevent_default: self.set_move_key(code, true),
        }
    }

    /// Отпускает клавишу движения камеры (`keyup`).
    pub fn on_key_up(&mut self, code: &str) {
        self.set_move_key(code, false);
    }

    /// Возвращает нормализованный вектор движения камеры `(dir_x, dir_y)` или `None`.
    pub fn move_direction(&self) -> Option<(f32, f32)> {
        let mx = f32::from(self.d || self.right) - f32::from(self.a || self.left);
        let my = f32::from(self.s || self.down) - f32::from(self.w || self.up);
        if mx == 0.0 && my == 0.0 {
            return None;
        }
        let len = mx.hypot(my);
        Some((mx / len, my / len))
    }

    fn set_move_key(&mut self, code: &str, pressed: bool) -> bool {
        match code {
            "KeyW" => self.w = pressed,
            "KeyS" => self.s = pressed,
            "KeyA" => self.a = pressed,
            "KeyD" => self.d = pressed,
            "ArrowUp" => {
                self.up = pressed;
                return true;
            }
            "ArrowDown" => {
                self.down = pressed;
                return true;
            }
            "ArrowLeft" => {
                self.left = pressed;
                return true;
            }
            "ArrowRight" => {
                self.right = pressed;
                return true;
            }
            _ => {}
        }
        false
    }
}
