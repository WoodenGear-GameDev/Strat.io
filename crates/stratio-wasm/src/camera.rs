//! Камера контекста `База` в браузерном клиенте (`stratio-wasm`).
//! Опирается на docs/client_and_controls.md §3–§4: зум к курсору, ручной пан
//! с ограничением по кругу обзора (`allowVisionClamp`) и возврат к Ядру.

/// Минимальный и максимальный масштаб камеры (1-в-1 из прототипа `camera.ts`).
const MIN_ZOOM: f32 = 0.55;
const MAX_ZOOM: f32 = 1.85;
/// Зона нечувствительности камеры в контексте `Дроны` (docs/client_and_controls.md §4).
const SQUAD_DEADZONE_PX: f32 = 22.0;
/// Скорость пружинного перелёта камеры `follow_transfer` после Гиперпрыжка/перелёта базы.
const FOLLOW_TRANSFER_SPEED: f32 = 8.0;

/// Два контекста камеры (docs/client_and_controls.md §4).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CameraContext {
    /// Камера и ввод привязаны к Ядру своей базы.
    Base,
    /// Камера и ввод привязаны к активной цели отряда `SquadTarget`.
    Drones,
}

/// Один круг раскрытого обзора игрока (своя база или живой дрон) для `allowVisionClamp`.
#[derive(Clone, Copy)]
pub struct VisionCircle {
    pub x: f32,
    pub y: f32,
    pub radius: f32,
}

/// Внутреннее состояние камеры в мировых координатах.
pub struct Camera {
    /// Мировая координата X точки, на которую смотрит центр экрана.
    pub x: f32,
    /// Мировая координата Y точки, на которую смотрит центр экрана.
    pub y: f32,
    /// Текущий масштаб (`1.0` = 1 мировой пиксель равен 1 CSS-пикселю).
    pub zoom: f32,
    /// Активный контекст (`База` или `Дроны`).
    context: CameraContext,
    /// Мировая координата X центра своей базы.
    base_x: f32,
    /// Мировая координата Y центра своей базы.
    base_y: f32,
    /// Плавный пружинный перелёт камеры к новой позиции базы (`follow_transfer`).
    follow_transfer: bool,
    /// Ширина окна канваса в CSS-пикселях.
    view_w: f32,
    /// Высота окна канваса в CSS-пикселях.
    view_h: f32,
}

impl Camera {
    /// Создаёт камеру, наведённую на Ядро `(0, 0)` с масштабом `1.0` в контексте `База`.
    pub fn new(view_w: f32, view_h: f32) -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            zoom: 1.0,
            context: CameraContext::Base,
            base_x: 0.0,
            base_y: 0.0,
            follow_transfer: false,
            view_w,
            view_h,
        }
    }

    /// Возвращает текущий контекст камеры (`Base` или `Drones`).
    pub fn context(&self) -> CameraContext {
        self.context
    }

    /// Переключает контекст камеры без немедленного прыжка координат.
    pub fn set_context(&mut self, context: CameraContext) {
        self.context = context;
    }

    /// Запускает плавный пружинный перелёт камеры к `base_origin` (при Гиперпрыжке/перелёте базы).
    pub fn start_follow_transfer(&mut self) {
        if self.context == CameraContext::Base {
            self.follow_transfer = true;
        }
    }

    /// Шагает пружинный перелёт `follow_transfer`; отключается сам при приближении ближе `2` px.
    pub fn step_follow_transfer(&mut self, dt_sec: f32) -> bool {
        if !self.follow_transfer {
            return false;
        }
        let dx = self.base_x - self.x;
        let dy = self.base_y - self.y;
        let dist = dx.hypot(dy);
        if dist <= 2.0 {
            self.x = self.base_x;
            self.y = self.base_y;
            self.follow_transfer = false;
            return true;
        }
        let alpha = 1.0 - (-FOLLOW_TRANSFER_SPEED * dt_sec).exp();
        self.x += dx * alpha;
        self.y += dy * alpha;
        true
    }

    /// Центрирует камеру на мировой точке `(x, y)` в пределах открытых кругов обзора (`allowVisionClamp`).
    pub fn focus_point(&mut self, x: f32, y: f32, vision_circles: &[VisionCircle]) {
        self.follow_transfer = false;
        self.x = x;
        self.y = y;
        self.clamp_to_vision(vision_circles);
    }

    /// Мягко подтягивает камеру к `SquadTarget` с зоной нечувствительности `deadzone = 22` CSS-px,
    /// удерживая центр экрана внутри открытых кругов обзора. Возвращает `true`, если камера сдвинулась.
    pub fn follow_target(
        &mut self,
        target_x: f32,
        target_y: f32,
        vision_circles: &[VisionCircle],
    ) -> bool {
        let prev_x = self.x;
        let prev_y = self.y;
        let deadzone_world = SQUAD_DEADZONE_PX / self.zoom;
        let dx = target_x - self.x;
        let dy = target_y - self.y;
        let dist = dx.hypot(dy);
        if dist > deadzone_world {
            let move_dist = dist - deadzone_world;
            self.x += dx / dist * move_dist;
            self.y += dy / dist * move_dist;
        }
        self.clamp_to_vision(vision_circles);
        (self.x - prev_x).hypot(self.y - prev_y) > 0.25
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
    /// `(screen_x, screen_y)` осталась ровно под курсором, и удерживает камеру в кругах обзора.
    pub fn zoom_at(
        &mut self,
        screen_x: f32,
        screen_y: f32,
        factor: f32,
        vision_circles: &[VisionCircle],
    ) {
        // 1. Запоминаем, на какую мировую точку указывает курсор ДО изменения масштаба.
        let (world_x, world_y) = self.screen_to_world(screen_x, screen_y);

        // 2. Применяем новый зум и зажимаем его в пределах [MIN_ZOOM, MAX_ZOOM]
        // (`.clamp(...)` работает точно так же, как `num.clamp(min, max)` в Dart).
        self.zoom = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);

        // 3. Сдвигаем центр камеры так, чтобы `(world_x, world_y)` при новом зуме
        // снова проецировалась ровно в экранную точку `(screen_x, screen_y)`.
        self.x = world_x - (screen_x - self.view_w * 0.5) / self.zoom;
        self.y = world_y - (screen_y - self.view_h * 0.5) / self.zoom;

        self.clamp_to_vision(vision_circles);
    }

    /// Сдвигает камеру на экранное смещение перетаскивания `(dx_screen, dy_screen)`
    /// (тащим карту вправо → камера едет влево) и удерживает её в пределах кругов обзора.
    pub fn pan_by_screen(
        &mut self,
        dx_screen: f32,
        dy_screen: f32,
        vision_circles: &[VisionCircle],
    ) {
        // Делим на `self.zoom`, чтобы при любом масштабе карта «прилипала» к курсору 1-в-1.
        self.follow_transfer = false;
        self.x -= dx_screen / self.zoom;
        self.y -= dy_screen / self.zoom;

        self.clamp_to_vision(vision_circles);
    }

    /// Возвращает камеру ровно на Ядро своей базы (клавиша `Space` / кнопка `База`).
    pub fn reset_to_base(&mut self) {
        self.follow_transfer = false;
        self.context = CameraContext::Base;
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

    /// Ограничивает позицию камеры объединением кругов обзора (`allowVisionClamp`).
    /// Если камера уже внутри хотя бы одного круга — не трогаем; иначе проецируем на границу ближайшего.
    fn clamp_to_vision(&mut self, vision_circles: &[VisionCircle]) {
        if vision_circles.is_empty() {
            return;
        }
        let mut best_excess = f32::INFINITY;
        let mut best_proj = (self.x, self.y);

        for circle in vision_circles {
            let dx = self.x - circle.x;
            let dy = self.y - circle.y;
            let dist = dx.hypot(dy);
            if dist <= circle.radius {
                return;
            }
            let excess = dist - circle.radius;
            if excess < best_excess {
                best_excess = excess;
                let scale = circle.radius / dist;
                best_proj = (circle.x + dx * scale, circle.y + dy * scale);
            }
        }

        self.x = best_proj.0;
        self.y = best_proj.1;
    }
}
