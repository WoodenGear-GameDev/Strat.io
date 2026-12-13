//! Детектор двойного тапа (только для `touch`) без задержки одиночного тапа.
//! Опирается на docs/client_and_controls.md §5: 2 касания за `<= 260` мс в радиусе `28` CSS-px.

/// Максимальный интервал между двумя тапами в миллисекундах (комфортное окно для Android/iOS).
const DOUBLE_TAP_MAX_MS: f64 = 360.0;
/// Максимальное расстояние между двумя тапами в экранных CSS-пикселях.
const DOUBLE_TAP_MAX_DIST_PX: f32 = 38.0;

/// Хранит время и экранную точку последнего одиночного касания пальцем.
pub struct DoubleTapDetector {
    last_tap: Option<(f64, f32, f32)>,
}

impl DoubleTapDetector {
    /// Создаёт пустой детектор.
    pub fn new() -> Self {
        Self { last_tap: None }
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

    /// Сбрасывает запомненный тап (например, при переходе на свайп или 2-пальцевый пинч).
    pub fn clear(&mut self) {
        self.last_tap = None;
    }
}
