//! Камера браузерного клиента (`stratio-wasm`): явный конечный автомат `CameraMode`.
//! Опирается на docs/client_and_controls.md §3–§4: зум к курсору, ручной пан
//! в пределах арены, однократный подлёт к цели отряда и пружинный перелёт к базе.

/// Минимальный и максимальный масштаб камеры (1-в-1 из прототипа `camera.ts`).
const MIN_ZOOM: f32 = 0.55;
const MAX_ZOOM: f32 = 1.85;
/// Скорость плавной пружины камеры при перелёте к базе (`TransferToBase`).
const FOLLOW_SPEED: f32 = 8.0;
/// Длительность и базовая скорость однократного `smoothstep`-перелёта камеры к цели отряда.
const GLIDE_MIN_SEC: f32 = 0.30;
const GLIDE_MAX_SEC: f32 = 0.48;
const GLIDE_SPEED_PX_SEC: f32 = 1600.0;
/// Доля ширины/высоты экрана вокруг центра, внутри которой клик-приказ не сдвигает камеру.
const ORDER_CALM_ZONE_RATIO: f32 = 0.30;

/// Параметры однократного плавного перелёта камеры (`cubic smoothstep`).
#[derive(Clone, Copy, PartialEq)]
struct CameraGlide {
    start_x: f32,
    start_y: f32,
    elapsed_sec: f32,
    /// `0.0` до первого кадра `step_follow`, где длительность вычисляется по дистанции.
    duration_sec: f32,
}

/// Три взаимоисключающих режима камеры: перелёт к базе невозможен в режиме `Дроны`.
#[derive(Clone, Copy, PartialEq)]
enum CameraMode {
    /// Свободная камера в контексте своей базы.
    Base,
    /// Плавный пружинный перелёт камеры к новой позиции базы после Гиперпрыжка.
    TransferToBase,
    /// Контекст отряда: при `glide = Some(...)` камера один раз плавно долетает до `SquadTarget`.
    Drones { glide: Option<CameraGlide> },
}

/// Внутреннее состояние камеры в мировых координатах.
pub struct Camera {
    /// Мировая координата X точки, на которую смотрит центр экрана.
    pub x: f32,
    /// Мировая координата Y точки, на которую смотрит центр экрана.
    pub y: f32,
    /// Текущий масштаб (`1.0` = 1 мировой пиксель равен 1 CSS-пикселю).
    pub zoom: f32,
    /// Активный режим камеры (`Base`, `TransferToBase` или `Drones`).
    mode: CameraMode,
    /// Мировая позиция своей базы (куда возвращает `reset_to_base` и `TransferToBase`).
    base_origin: (f32, f32),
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
            base_origin: (0.0, 0.0),
            arena_radius,
            view_w,
            view_h,
        }
    }

    pub fn is_drones(&self) -> bool {
        matches!(self.mode, CameraMode::Drones { .. })
    }

    /// Запускает плавный пружинный перелёт камеры к базе (только если игрок в контексте `Base`).
    pub fn start_transfer_to_base(&mut self) {
        if self.mode == CameraMode::Base {
            self.mode = CameraMode::TransferToBase;
        }
    }

    /// Переключает камеру в режим `Drones` и запускает однократный `smoothstep`-подлёт к цели.
    pub fn focus_drones(&mut self) {
        self.mode = CameraMode::Drones {
            glide: Some(CameraGlide {
                start_x: self.x,
                start_y: self.y,
                elapsed_sec: 0.0,
                duration_sec: 0.0,
            }),
        };
    }

    /// Переводит камеру в режим `Drones` по клику-приказу; подлёт запускается только если цель
    /// лежит за пределами центральной спокойной зоны экрана (`ORDER_CALM_ZONE_RATIO`).
    pub fn focus_drones_on_order(&mut self, tx: f32, ty: f32) {
        let dx_screen = (tx - self.x).abs() * self.zoom;
        let dy_screen = (ty - self.y).abs() * self.zoom;
        let inside_calm = dx_screen <= self.view_w * ORDER_CALM_ZONE_RATIO
            && dy_screen <= self.view_h * ORDER_CALM_ZONE_RATIO;
        self.mode = CameraMode::Drones {
            glide: (!inside_calm).then_some(CameraGlide {
                start_x: self.x,
                start_y: self.y,
                elapsed_sec: 0.0,
                duration_sec: 0.0,
            }),
        };
    }

    /// Единый плавный шаг автоследования камеры (`TransferToBase` после прыжка и `smoothstep` в `Drones`).
    pub fn step_follow(
        &mut self,
        dt_sec: f32,
        squad_target: Option<(f32, f32)>,
        allow_squad_follow: bool,
    ) {
        let alpha = 1.0 - (-FOLLOW_SPEED * dt_sec).exp();
        match &mut self.mode {
            CameraMode::Base => {}
            CameraMode::TransferToBase => {
                let dx = self.base_origin.0 - self.x;
                let dy = self.base_origin.1 - self.y;
                if dx.hypot(dy) <= 2.0 {
                    self.x = self.base_origin.0;
                    self.y = self.base_origin.1;
                    self.mode = CameraMode::Base;
                } else {
                    self.x += dx * alpha;
                    self.y += dy * alpha;
                }
            }
            CameraMode::Drones { glide } => {
                let Some(g) = glide.as_mut() else {
                    return;
                };
                if !allow_squad_follow {
                    return;
                }
                let Some((tx, ty)) = squad_target else {
                    *glide = None;
                    return;
                };
                if g.duration_sec <= 0.0 {
                    let dist = (tx - g.start_x).hypot(ty - g.start_y);
                    if dist <= 2.0 {
                        *glide = None;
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
                if t >= 1.0 {
                    *glide = None;
                }
                self.clamp_to_arena();
            }
        }
    }

    /// Обновляет мировую позицию своей базы; при `recenter == true` сразу переносит туда камеру.
    pub fn set_base_origin(&mut self, origin: (f32, f32), recenter: bool) {
        self.base_origin = origin;
        if recenter {
            self.mode = CameraMode::Base;
            self.x = origin.0;
            self.y = origin.1;
        }
    }

    /// Обновляет размеры окна просмотра при ресайзе браузера.
    pub fn set_viewport(&mut self, view_w: f32, view_h: f32) {
        self.view_w = view_w;
        self.view_h = view_h;
    }

    /// Меняет масштаб в `factor` раз, сохраняя мировую точку под `(screen_x, screen_y)` на месте.
    pub fn zoom_at(&mut self, screen_x: f32, screen_y: f32, factor: f32) {
        let (world_x, world_y) = self.screen_to_world(screen_x, screen_y);
        self.zoom = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        self.x = world_x - (screen_x - self.view_w * 0.5) / self.zoom;
        self.y = world_y - (screen_y - self.view_h * 0.5) / self.zoom;
        self.clamp_to_arena();
    }

    /// Сдвигает камеру на экранное смещение перетаскивания `(dx_screen, dy_screen)` в пределах арены.
    pub fn pan_by_screen(&mut self, dx_screen: f32, dy_screen: f32) {
        // Ручной пан прерывает автоматический перелёт (`TransferToBase` и автоподлёт в `Drones`).
        match &mut self.mode {
            CameraMode::TransferToBase => self.mode = CameraMode::Base,
            CameraMode::Drones { glide } => *glide = None,
            CameraMode::Base => {}
        }
        self.x -= dx_screen / self.zoom;
        self.y -= dy_screen / self.zoom;
        self.clamp_to_arena();
    }

    /// Возвращает камеру ровно на Ядро своей базы и переводит её в режим `Base`.
    pub fn reset_to_base(&mut self) {
        self.mode = CameraMode::Base;
        self.x = self.base_origin.0;
        self.y = self.base_origin.1;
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
