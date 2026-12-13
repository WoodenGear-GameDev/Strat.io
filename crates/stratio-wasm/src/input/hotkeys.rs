//! Обработка клавиатуры и горячих клавиш ПК (`stratio-wasm`).
//! Опирается на docs/client_and_controls.md §3 (`WASD` / Стрелки, `Q`/`~`/`E`/`Tab`/`Space`/`F`/`H`).

/// Тактическая команда, вызванная однократным нажатием горячей клавиши.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum HotkeyAction {
    None,
    PreventDefault,
    FocusBase,
    FocusDrones,
    ToggleContext,
    CenterCurrent,
    ToggleAutoReinforce,
    RecallHome,
}

/// Состояние зажатых клавиш движения камеры (`WASD` и Стрелки).
///
/// Храним 8 отдельных `bool` (а не 4 направления), чтобы одновременное зажатие
/// `W` + `ArrowUp` и отпускание одной из них не останавливало движение камеры.
pub struct HotkeyState {
    w: bool,
    a: bool,
    s: bool,
    d: bool,
    up: bool,
    down: bool,
    left: bool,
    right: bool,
}

impl HotkeyState {
    /// Создаёт пустое состояние — ни одна клавиша не зажата.
    pub fn new() -> Self {
        Self {
            w: false,
            a: false,
            s: false,
            d: false,
            up: false,
            down: false,
            left: false,
            right: false,
        }
    }

    /// Обрабатывает нажатие клавиши по физическому коду браузера (`KeyboardEvent.code`).
    pub fn on_key_down(&mut self, code: &str) -> HotkeyAction {
        match code {
            "KeyW" => {
                self.w = true;
                HotkeyAction::None
            }
            "KeyS" => {
                self.s = true;
                HotkeyAction::None
            }
            "KeyA" => {
                self.a = true;
                HotkeyAction::None
            }
            "KeyD" => {
                self.d = true;
                HotkeyAction::None
            }
            "ArrowUp" => {
                self.up = true;
                HotkeyAction::PreventDefault
            }
            "ArrowDown" => {
                self.down = true;
                HotkeyAction::PreventDefault
            }
            "ArrowLeft" => {
                self.left = true;
                HotkeyAction::PreventDefault
            }
            "ArrowRight" => {
                self.right = true;
                HotkeyAction::PreventDefault
            }
            "KeyQ" | "Backquote" => HotkeyAction::FocusBase,
            "KeyE" => HotkeyAction::FocusDrones,
            "Tab" => HotkeyAction::ToggleContext,
            "Space" => HotkeyAction::CenterCurrent,
            "KeyF" => HotkeyAction::ToggleAutoReinforce,
            "KeyH" => HotkeyAction::RecallHome,
            _ => HotkeyAction::None,
        }
    }

    /// Обрабатывает отпускание клавиши (`KeyboardEvent.code`).
    pub fn on_key_up(&mut self, code: &str) {
        match code {
            "KeyW" => self.w = false,
            "KeyS" => self.s = false,
            "KeyA" => self.a = false,
            "KeyD" => self.d = false,
            "ArrowUp" => self.up = false,
            "ArrowDown" => self.down = false,
            "ArrowLeft" => self.left = false,
            "ArrowRight" => self.right = false,
            _ => {}
        }
    }

    /// Сбрасывает все зажатые клавиши (вызывается на `window.blur`, чтобы при Alt+Tab камера не «залипала»).
    pub fn clear(&mut self) {
        self.w = false;
        self.a = false;
        self.s = false;
        self.d = false;
        self.up = false;
        self.down = false;
        self.left = false;
        self.right = false;
    }

    /// Возвращает единичный (нормализованный) вектор направления камеры `(dir_x, dir_y)`,
    /// либо `None`, если клавиши движения не зажаты или взаимно компенсируют друг друга (например `A + D`).
    pub fn move_direction(&self) -> Option<(f32, f32)> {
        let right = if self.d || self.right { 1.0 } else { 0.0 };
        let left = if self.a || self.left { 1.0 } else { 0.0 };
        let down = if self.s || self.down { 1.0 } else { 0.0 };
        let up = if self.w || self.up { 1.0 } else { 0.0 };

        let mx: f32 = right - left;
        let my: f32 = down - up;

        if mx == 0.0 && my == 0.0 {
            return None;
        }

        // Делим на длину вектора `hypot(mx, my)`, чтобы по диагонали (`W + D`, длина √2 ≈ 1.414)
        // камера не ехала на 41% быстрее, чем по прямой.
        let len = mx.hypot(my);
        Some((mx / len, my / len))
    }
}
