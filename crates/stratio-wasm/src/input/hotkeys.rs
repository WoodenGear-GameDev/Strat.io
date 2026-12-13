//! Состояние зажатых клавиш движения камеры (`WASD` и Стрелки).
//! Опирается на docs/client_and_controls.md §3.

/// Хранит 8 флагов (`WASD` + 4 Стрелки), чтобы одновременное зажатие `W` + `ArrowUp`
/// и отпускание одной из клавиш не останавливало движение камеры.
#[derive(Default)]
pub struct HeldMoveKeys {
    w: bool,
    a: bool,
    s: bool,
    d: bool,
    up: bool,
    down: bool,
    left: bool,
    right: bool,
}

impl HeldMoveKeys {
    pub fn new() -> Self {
        Self::default()
    }

    /// Обновляет флаг клавиши движения по `KeyboardEvent.code`.
    /// Возвращает `true`, если это стрелка и браузеру нужно вызвать `preventDefault()`.
    pub fn set_key(&mut self, code: &str, pressed: bool) -> bool {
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

    /// Сбрасывает все зажатые клавиши (на `window.blur`, чтобы камера не «залипала»).
    pub fn clear(&mut self) {
        *self = Self::default();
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
}
