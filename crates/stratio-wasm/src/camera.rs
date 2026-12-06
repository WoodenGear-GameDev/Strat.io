//! Камера локального игрока (`stratio-wasm::camera`).
//!
//! Хранит мировую точку в центре экрана `(x, y)`, масштаб `zoom`, размеры
//! окна браузера (`viewport_w`, `viewport_h`) и состояние панорамирования мышью.
//! Камера существует только на клиенте — сервер о ней ничего не знает.

use crate::config::CameraConfig;

/// Состояние 2D-камеры игрока.
pub struct Camera {
    /// Мировая координата X точки, находящейся ровно в центре экрана.
    pub x: f32,
    /// Мировая координата Y точки, находящейся ровно в центре экрана.
    pub y: f32,
    /// Текущий масштаб (1.0 = 1 мировая единица равна 1 CSS-пикселю).
    pub zoom: f32,
    /// Ширина канваса в CSS-пикселях (обновляется каждый кадр из `tick_frame`).
    pub viewport_w: f32,
    /// Высота канваса в CSS-пикселях.
    pub viewport_h: f32,
    /// Зажата ли сейчас кнопка панорамирования (ПКМ или СКМ).
    is_panning: bool,
    /// Экранные координаты курсора в предыдущем событии `pointermove`,
    /// чтобы вычислять дельту сдвига мыши при перетаскивании.
    last_pointer_x: f32,
    last_pointer_y: f32,
}

impl Camera {
    /// Создаёт камеру в начале координат с дефолтным зумом из `CameraConfig`.
    pub fn new(cam_cfg: &CameraConfig) -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            zoom: cam_cfg.default_zoom,
            viewport_w: 1.0,
            viewport_h: 1.0,
            is_panning: false,
            last_pointer_x: 0.0,
            last_pointer_y: 0.0,
        }
    }

    /// Переводит экранные координаты `(sx, sy)` (левый верхний угол = `0, 0`)
    /// в мировые координаты арены `(wx, wy)`.
    ///
    /// Формула обратна трансформации `worldLayer` в PixiJS:
    /// сначала смещаем точку относительно центра экрана (`viewport / 2`),
    /// затем делим на `zoom` и прибавляем мировой центр камеры.
    pub fn screen_to_world(&self, sx: f32, sy: f32) -> (f32, f32) {
        let wx = self.x + (sx - self.viewport_w * 0.5) / self.zoom;
        let wy = self.y + (sy - self.viewport_h * 0.5) / self.zoom;
        (wx, wy)
    }

    /// Начинает панорамирование, запоминая стартовую позицию курсора.
    pub fn begin_pan(&mut self, sx: f32, sy: f32) {
        self.is_panning = true;
        self.last_pointer_x = sx;
        self.last_pointer_y = sy;
    }

    /// Завершает панорамирование при отпускании кнопки мыши.
    pub fn end_pan(&mut self) {
        self.is_panning = false;
    }

    /// Сдвигает камеру на дельту перемещения мыши, если панорамирование активно.
    ///
    /// Знак «минус» нужен, чтобы карта «тянулась» за рукой (как в Google Maps),
    /// а деление на `zoom` гарантирует, что сдвиг курсора на 100 пикселей
    /// всегда сдвигает картинку ровно на 100 пикселей независимо от приближения.
    pub fn drag_pan(&mut self, sx: f32, sy: f32) {
        if !self.is_panning {
            return;
        }
        let dx = sx - self.last_pointer_x;
        let dy = sy - self.last_pointer_y;
        self.last_pointer_x = sx;
        self.last_pointer_y = sy;
        self.x -= dx / self.zoom;
        self.y -= dy / self.zoom;
    }

    /// Масштабирует камеру колёсиком «в точку под курсором».
    ///
    /// Хитрость в том, чтобы мировая точка под мышкой до зума (`before`)
    /// и после зума (`after`) совпала: разницу `before - after` мы добавляем
    /// к позиции камеры, поэтому при приближении карта не «уезжает» в сторону.
    pub fn zoom_at(&mut self, delta_y: f32, cursor_x: f32, cursor_y: f32, cam_cfg: &CameraConfig) {
        if !delta_y.is_finite() || !cursor_x.is_finite() || !cursor_y.is_finite() {
            return;
        }
        let (before_x, before_y) = self.screen_to_world(cursor_x, cursor_y);
        // Экспонента `e^(-delta * k)` делает зум симметричным: шаг вверх + шаг вниз
        // возвращают точно исходный масштаб, и одинаково плавно работает на мыши и тачпаде.
        let factor = (-delta_y * cam_cfg.wheel_zoom_sensitivity).exp();
        self.zoom = (self.zoom * factor).clamp(cam_cfg.min_zoom, cam_cfg.max_zoom);
        let (after_x, after_y) = self.screen_to_world(cursor_x, cursor_y);
        self.x += before_x - after_x;
        self.y += before_y - after_y;
    }
}
