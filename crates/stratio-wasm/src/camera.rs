//! Камера контекста `База` в браузерном клиенте (`stratio-wasm`).
//! Опирается на docs/client_and_controls.md §3–§4: зум к курсору, ручной пан
//! с ограничением по кругу обзора (`allowVisionClamp`) и возврат к Ядру.

/// Минимальный и максимальный масштаб камеры (1-в-1 из прототипа `camera.ts`).
const MIN_ZOOM: f32 = 0.55;
const MAX_ZOOM: f32 = 1.85;

/// Внутреннее состояние камеры в мировых координатах.
pub struct Camera {
    /// Мировая координата X точки, на которую смотрит центр экрана.
    pub x: f32,
    /// Мировая координата Y точки, на которую смотрит центр экрана.
    pub y: f32,
    /// Текущий масштаб (`1.0` = 1 мировой пиксель равен 1 CSS-пикселю).
    pub zoom: f32,
    /// Мировая координата X центра своей базы (вокруг неё работает `allowVisionClamp` и `Space`).
    base_x: f32,
    /// Мировая координата Y центра своей базы.
    base_y: f32,
    /// Ширина окна канваса в CSS-пикселях.
    view_w: f32,
    /// Высота окна канваса в CSS-пикселях.
    view_h: f32,
}

impl Camera {
    /// Создаёт камеру, наведённую на Ядро `(0, 0)` с масштабом `1.0`.
    pub fn new(view_w: f32, view_h: f32) -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            zoom: 1.0,
            base_x: 0.0,
            base_y: 0.0,
            view_w,
            view_h,
        }
    }

    /// Обновляет мировую позицию своей базы; при `recenter == true` сразу переносит туда камеру.
    pub fn set_base_origin(&mut self, base_x: f32, base_y: f32, recenter: bool) {
        self.base_x = base_x;
        self.base_y = base_y;
        if recenter {
            self.x = base_x;
            self.y = base_y;
        }
    }

    /// Обновляет размеры окна просмотра при ресайзе браузера.
    /// `&mut self` разрешает изменять поля камеры (в Dart это обычный метод, меняющий `this`).
    pub fn set_viewport(&mut self, view_w: f32, view_h: f32) {
        self.view_w = view_w;
        self.view_h = view_h;
    }

    /// Меняет масштаб в `factor` раз так, чтобы мировая точка под экранным курсором
    /// `(screen_x, screen_y)` осталась ровно под курсором, и удерживает камеру в круге обзора.
    pub fn zoom_at(&mut self, screen_x: f32, screen_y: f32, factor: f32, vision_radius: f32) {
        // 1. Запоминаем, на какую мировую точку указывает курсор ДО изменения масштаба.
        let (world_x, world_y) = self.screen_to_world(screen_x, screen_y);

        // 2. Применяем новый зум и зажимаем его в пределах [MIN_ZOOM, MAX_ZOOM]
        // (`.clamp(...)` работает точно так же, как `num.clamp(min, max)` в Dart).
        self.zoom = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);

        // 3. Сдвигаем центр камеры так, чтобы `(world_x, world_y)` при новом зуме
        // снова проецировалась ровно в экранную точку `(screen_x, screen_y)`.
        self.x = world_x - (screen_x - self.view_w * 0.5) / self.zoom;
        self.y = world_y - (screen_y - self.view_h * 0.5) / self.zoom;

        self.clamp_to_vision(vision_radius);
    }

    /// Сдвигает камеру на экранное смещение перетаскивания `(dx_screen, dy_screen)`
    /// (тащим карту вправо → камера едет влево) и удерживает её в пределах `vision_radius`.
    pub fn pan_by_screen(&mut self, dx_screen: f32, dy_screen: f32, vision_radius: f32) {
        // Делим на `self.zoom`, чтобы при любом масштабе карта «прилипала» к курсору 1-в-1.
        self.x -= dx_screen / self.zoom;
        self.y -= dy_screen / self.zoom;

        self.clamp_to_vision(vision_radius);
    }

    /// Возвращает камеру ровно на Ядро своей базы (клавиша `Space` / кнопка `База`).
    pub fn reset_to_base(&mut self) {
        self.x = self.base_x;
        self.y = self.base_y;
    }

    /// Переводит экранные пиксели `(screen_x, screen_y)` (от левого верхнего угла канваса)
    /// в мировые координаты `(world_x, world_y)` относительно Ядра `(0, 0)`.
    /// `&self` означает, что метод только читает поля камеры и ничего не меняет.
    pub fn screen_to_world(&self, screen_x: f32, screen_y: f32) -> (f32, f32) {
        let world_x = self.x + (screen_x - self.view_w * 0.5) / self.zoom;
        let world_y = self.y + (screen_y - self.view_h * 0.5) / self.zoom;
        (world_x, world_y)
    }

    /// Возвращает экранный сдвиг контейнера `world` (`offset_x`, `offset_y`), при котором
    /// мировая точка `(self.x, self.y)` оказывается ровно в центре окна `(view_w / 2, view_h / 2)`.
    pub fn world_screen_offset(&self) -> (f32, f32) {
        let offset_x = self.view_w * 0.5 - self.x * self.zoom;
        let offset_y = self.view_h * 0.5 - self.y * self.zoom;
        (offset_x, offset_y)
    }

    /// Ограничивает позицию камеры кругом обзора `vision_radius` вокруг Ядра своей базы (`allowVisionClamp`).
    /// Если камера вышла за круг, мягко проецирует её обратно на окружность радиуса `vision_radius`.
    fn clamp_to_vision(&mut self, vision_radius: f32) {
        let dx = self.x - self.base_x;
        let dy = self.y - self.base_y;
        let dist = dx.hypot(dy);
        if dist > vision_radius {
            let scale = vision_radius / dist;
            self.x = self.base_x + dx * scale;
            self.y = self.base_y + dy * scale;
        }
    }
}
