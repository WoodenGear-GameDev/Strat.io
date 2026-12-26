//! Камера браузерного клиента (`stratio-wasm`): два контекста (`Base` / `Drones`) и единый
//! `cubic smoothstep`-перелёт `CameraGlide` для приказов дронам, движения базы, телепорта и возврата на базу.
//! Опирается на docs/client_and_controls.md §3–§4.

/// Опорная диагональ вьюпорта для адаптивного минимального масштаба.
const MAX_VISIBLE_DIAG: f32 = 4000.0;
/// Нижний и верхний пределы адаптивного `min_zoom` (телефоны .. 4K).
const MIN_ZOOM_FLOOR: f32 = 0.28;
const MIN_ZOOM_CEIL: f32 = 0.85;
/// Максимальный масштаб камеры.
const MAX_ZOOM: f32 = 1.85;
/// Длительность и базовая скорость единого `smoothstep`-перелёта камеры.
const GLIDE_MIN_SEC: f32 = 0.30;
const GLIDE_MAX_SEC: f32 = 0.48;
const GLIDE_SPEED_PX_SEC: f32 = 1600.0;
/// Максимальный покадровый сдвиг базы для мягкого сопровождения (выше — телепорт, обрабатывается через `glide`).
const BASE_DELTA_MAX_PX: f32 = 100.0;

/// Цель единого плавного перелёта камеры (`cubic smoothstep`).
#[derive(Clone, Copy, PartialEq)]
enum GlideTarget {
    Point(f32, f32),
    Base,
}

/// Параметры однократного плавного перелёта камеры (`cubic smoothstep`).
#[derive(Clone, Copy, PartialEq)]
struct CameraGlide {
    start_x: f32,
    start_y: f32,
    target: GlideTarget,
    elapsed_sec: f32,
    /// `0.0` до первого кадра `step_follow`, где длительность вычисляется по дистанции.
    duration_sec: f32,
}

/// Два контекста ввода и камеры: своя база (`Base`) или приказы отряду (`Drones`).
#[derive(Clone, Copy, PartialEq, Eq)]
enum CameraMode {
    Base,
    Drones,
}

/// Внутреннее состояние камеры в мировых координатах.
pub struct Camera {
    /// Мировая координата X точки, на которую смотрит центр экрана.
    pub x: f32,
    /// Мировая координата Y точки, на которую смотрит центр экрана.
    pub y: f32,
    /// Текущий масштаб (`1.0` = 1 мировой пиксель равен 1 CSS-пикселю).
    pub zoom: f32,
    /// Активный контекст камеры (`Base` или `Drones`).
    mode: CameraMode,
    /// Активный однократный плавный перелёт (единый для дронов, `BaseMove`, телепорта и возврата на базу).
    glide: Option<CameraGlide>,
    /// Последняя известная 60 FPS позиция своей базы (для цели `GlideTarget::Base` и сопровождения при гравитации).
    base_origin: (f32, f32),
    /// Сдвигалась ли камера вручную (`pan_by_screen`) с момента прошлого `step_follow`.
    panned_this_frame: bool,
    /// Радиус круга арены, которым ограничен центр камеры.
    arena_radius: f32,
    /// Размер окна канваса в CSS-пикселях.
    view_w: f32,
    view_h: f32,
}

impl Camera {
    /// Создаёт камеру, наведённую на `(0, 0)` с масштабом `1.0` в режиме `Base`.
    pub fn new(view_w: f32, view_h: f32, arena_radius: f32) -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            zoom: 1.0,
            mode: CameraMode::Base,
            glide: None,
            base_origin: (0.0, 0.0),
            panned_this_frame: false,
            arena_radius,
            view_w,
            view_h,
        }
    }

    pub fn is_drones(&self) -> bool {
        self.mode == CameraMode::Drones
    }

    /// Запускает плавный перелёт к базе после телепорта (только если игрок в контексте `Base`).
    pub fn start_transfer_to_base(&mut self) {
        if self.mode == CameraMode::Base {
            self.glide = Some(self.make_glide(GlideTarget::Base));
        }
    }

    /// Переключает камеру в контекст `Drones` и (если передана цель) плавно перелетает к ней.
    pub fn focus_drones(&mut self, target: Option<(f32, f32)>) {
        self.mode = CameraMode::Drones;
        self.glide = target.map(|(x, y)| self.make_glide(GlideTarget::Point(x, y)));
    }

    /// Плавно перелетает к точке назначения `BaseMove` в контексте `Base`.
    pub fn focus_base_target(&mut self, x: f32, y: f32) {
        self.mode = CameraMode::Base;
        self.glide = Some(self.make_glide(GlideTarget::Point(x, y)));
    }

    /// Единый покадровый шаг камеры: `smoothstep`-перелёт или сопровождение базы при гравитации колец.
    pub fn step_follow(&mut self, dt_sec: f32, render_origin: (f32, f32)) {
        // Забираем и сразу сбрасываем флаг ручного сдвига, чтобы он действовал ровно один кадр.
        let panned = std::mem::take(&mut self.panned_this_frame);
        let base_dx = render_origin.0 - self.base_origin.0;
        let base_dy = render_origin.1 - self.base_origin.1;
        self.base_origin = render_origin;

        if let Some(mut g) = self.glide {
            let (tx, ty) = match g.target {
                GlideTarget::Point(x, y) => (x, y),
                GlideTarget::Base => self.base_origin,
            };
            if g.duration_sec <= 0.0 {
                let dist = (tx - g.start_x).hypot(ty - g.start_y);
                if dist <= 2.0 {
                    self.glide = None;
                    return;
                }
                g.duration_sec = (dist / GLIDE_SPEED_PX_SEC).clamp(GLIDE_MIN_SEC, GLIDE_MAX_SEC);
            }
            g.elapsed_sec += dt_sec;
            let t = (g.elapsed_sec / g.duration_sec).clamp(0.0, 1.0);
            // Кубический smoothstep: разгон с нулевой скорости и мягкая остановка на цели.
            let s = t * t * (3.0 - 2.0 * t);
            self.x = g.start_x + (tx - g.start_x) * s;
            self.y = g.start_y + (ty - g.start_y) * s;
            self.glide = if t >= 1.0 { None } else { Some(g) };
            self.clamp_to_arena();
        } else if self.mode == CameraMode::Base
            && !panned
            && (base_dx != 0.0 || base_dy != 0.0)
            && base_dx.hypot(base_dy) <= BASE_DELTA_MAX_PX
        {
            // При апгрейде Ядра и гравитации колец база плавно везёт камеру с собой.
            self.x += base_dx;
            self.y += base_dy;
            self.clamp_to_arena();
        }
    }

    /// Обновляет позицию базы; при `recenter == true` (первый спавн) мгновенно переносит туда камеру.
    pub fn set_base_origin(&mut self, origin: (f32, f32), recenter: bool) {
        if recenter {
            self.mode = CameraMode::Base;
            self.glide = None;
            self.base_origin = origin;
            self.panned_this_frame = false;
            self.x = origin.0;
            self.y = origin.1;
        }
    }

    /// Обновляет размеры окна просмотра при ресайзе браузера и дозажимает масштаб.
    pub fn set_viewport(&mut self, view_w: f32, view_h: f32) {
        self.view_w = view_w;
        self.view_h = view_h;
        self.zoom = self.zoom.clamp(self.min_zoom(), MAX_ZOOM);
    }

    /// Возвращает размеры окна просмотра `(view_w, view_h)` в CSS-пикселях.
    pub fn viewport(&self) -> (f32, f32) {
        (self.view_w, self.view_h)
    }

    /// Адаптивный минимальный масштаб камеры по диагонали вьюпорта.
    pub fn min_zoom(&self) -> f32 {
        (self.view_w.hypot(self.view_h) / MAX_VISIBLE_DIAG).clamp(MIN_ZOOM_FLOOR, MIN_ZOOM_CEIL)
    }

    /// Меняет масштаб в `factor` раз, сохраняя мировую точку под `(screen_x, screen_y)` на месте.
    pub fn zoom_at(&mut self, screen_x: f32, screen_y: f32, factor: f32) {
        let (world_x, world_y) = self.screen_to_world(screen_x, screen_y);
        self.zoom = (self.zoom * factor).clamp(self.min_zoom(), MAX_ZOOM);
        self.x = world_x - (screen_x - self.view_w * 0.5) / self.zoom;
        self.y = world_y - (screen_y - self.view_h * 0.5) / self.zoom;
        self.clamp_to_arena();
    }

    /// Меняет масштаб вокруг центра экрана; возвращает `true`, если масштаб пересёк `1.0`.
    pub fn zoom_center(&mut self, factor: f32) -> bool {
        let prev = self.zoom;
        self.zoom_at(self.view_w * 0.5, self.view_h * 0.5, factor);
        (prev < 1.0 && self.zoom >= 1.0) || (prev > 1.0 && self.zoom <= 1.0)
    }

    /// Сдвигает камеру на экранное смещение перетаскивания `(dx_screen, dy_screen)` в пределах арены.
    pub fn pan_by_screen(&mut self, dx_screen: f32, dy_screen: f32) {
        // Любой ручной пан прерывает активный автоперелёт камеры и подавляет сопровождение на этот кадр.
        self.glide = None;
        self.panned_this_frame = true;
        self.x -= dx_screen / self.zoom;
        self.y -= dy_screen / self.zoom;
        self.clamp_to_arena();
    }

    /// Плавно возвращает камеру на Ядро своей базы и переводит её в режим `Base`.
    pub fn reset_to_base(&mut self) {
        self.mode = CameraMode::Base;
        self.glide = Some(self.make_glide(GlideTarget::Base));
    }

    /// Переводит экранные CSS-пиксели в мировые координаты.
    pub fn screen_to_world(&self, screen_x: f32, screen_y: f32) -> (f32, f32) {
        let world_x = self.x + (screen_x - self.view_w * 0.5) / self.zoom;
        let world_y = self.y + (screen_y - self.view_h * 0.5) / self.zoom;
        (world_x, world_y)
    }

    /// Возвращает экранный сдвиг контейнера `world`, при котором `(self.x, self.y)` в центре окна.
    pub fn world_screen_offset(&self) -> (f32, f32) {
        let offset_x = self.view_w * 0.5 - self.x * self.zoom;
        let offset_y = self.view_h * 0.5 - self.y * self.zoom;
        (offset_x, offset_y)
    }

    fn make_glide(&self, target: GlideTarget) -> CameraGlide {
        CameraGlide {
            start_x: self.x,
            start_y: self.y,
            target,
            elapsed_sec: 0.0,
            duration_sec: 0.0,
        }
    }

    /// Ограничивает центр камеры кругом арены `arena_radius`.
    fn clamp_to_arena(&mut self) {
        let dist = self.x.hypot(self.y);
        if dist > self.arena_radius && dist > 0.001 {
            let scale = self.arena_radius / dist;
            self.x *= scale;
            self.y *= scale;
        }
    }
}
