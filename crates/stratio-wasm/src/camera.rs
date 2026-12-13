//! Камера браузерного клиента (`stratio-wasm`): явный конечный автомат `CameraMode`.
//! Опирается на docs/client_and_controls.md §3–§4: зум к курсору, ручной пан
//! с ограничением по кругам обзора (`allowVisionClamp`) и пружинный перелёт к базе.

use stratio_core::movement::VisionArea;

/// Минимальный и максимальный масштаб камеры (1-в-1 из прототипа `camera.ts`).
const MIN_ZOOM: f32 = 0.55;
const MAX_ZOOM: f32 = 1.85;
/// Зона нечувствительности камеры в контексте `Дроны` (docs/client_and_controls.md §4).
const SQUAD_DEADZONE_PX: f32 = 22.0;
/// Скорость плавной пружины камеры (для `TransferToBase` и слежения `Drones`).
const FOLLOW_SPEED: f32 = 8.0;

/// Три взаимоисключающих режима камеры: перелёт к базе невозможен в режиме `Дроны`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CameraMode {
    /// Свободная камера в контексте своей базы.
    Base,
    /// Плавный пружинный перелёт камеры к новой позиции базы после Гиперпрыжка.
    TransferToBase,
    /// Слежение за активной целью отряда `SquadTarget`.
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
    /// Активный режим камеры (`Base`, `TransferToBase` или `Drones`).
    mode: CameraMode,
    /// Мировая позиция своей базы (куда возвращает `reset_to_base` и `TransferToBase`).
    base_origin: (f32, f32),
    /// Размер окна канваса в CSS-пикселях.
    view_w: f32,
    view_h: f32,
}

impl Camera {
    /// Создаёт камеру, наведённую на `(0, 0)` с масштабом `1.0` в режиме `Base`.
    pub fn new(view_w: f32, view_h: f32) -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            zoom: 1.0,
            mode: CameraMode::Base,
            base_origin: (0.0, 0.0),
            view_w,
            view_h,
        }
    }

    pub fn is_drones(&self) -> bool {
        self.mode == CameraMode::Drones
    }

    /// Запускает плавный пружинный перелёт камеры к базе (только если игрок в контексте `Base`).
    pub fn start_transfer_to_base(&mut self) {
        if self.mode == CameraMode::Base {
            self.mode = CameraMode::TransferToBase;
        }
    }

    /// Переключает камеру в режим `Drones`; плавный подлёт к цели выполнит `step_follow`.
    pub fn focus_drones(&mut self) {
        self.mode = CameraMode::Drones;
    }

    /// Единый плавный шаг автоследования камеры (`TransferToBase` после прыжка и `Drones` за целью).
    pub fn step_follow(
        &mut self,
        dt_sec: f32,
        squad_target: Option<(f32, f32)>,
        allow_squad_follow: bool,
        vision: &[VisionArea],
    ) {
        let alpha = 1.0 - (-FOLLOW_SPEED * dt_sec).exp();
        match self.mode {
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
            CameraMode::Drones => {
                let (Some((tx, ty)), true) = (squad_target, allow_squad_follow) else {
                    return;
                };
                // Сначала зажимаем целевую точку в обзоре, затем мягко подтягиваем камеру —
                // без однокадровых телепортов и скачков между кругами обзора разных дронов.
                let (gx, gy) = clamp_point_to_vision(tx, ty, vision);
                let deadzone_world = SQUAD_DEADZONE_PX / self.zoom;
                let dx = gx - self.x;
                let dy = gy - self.y;
                let dist = dx.hypot(dy);
                if dist > deadzone_world {
                    let move_dist = (dist - deadzone_world) * alpha;
                    self.x += dx / dist * move_dist;
                    self.y += dy / dist * move_dist;
                }
                self.clamp_to_vision(vision);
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
    pub fn zoom_at(&mut self, screen_x: f32, screen_y: f32, factor: f32, vision: &[VisionArea]) {
        let (world_x, world_y) = self.screen_to_world(screen_x, screen_y);
        self.zoom = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        self.x = world_x - (screen_x - self.view_w * 0.5) / self.zoom;
        self.y = world_y - (screen_y - self.view_h * 0.5) / self.zoom;
        self.clamp_to_vision(vision);
    }

    /// Сдвигает камеру на экранное смещение перетаскивания `(dx_screen, dy_screen)` с `allowVisionClamp`.
    pub fn pan_by_screen(&mut self, dx_screen: f32, dy_screen: f32, vision: &[VisionArea]) {
        // Ручной пан прерывает автоматический перелёт `TransferToBase`, но сохраняет контекст `Drones`.
        if self.mode == CameraMode::TransferToBase {
            self.mode = CameraMode::Base;
        }
        self.x -= dx_screen / self.zoom;
        self.y -= dy_screen / self.zoom;
        self.clamp_to_vision(vision);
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

    /// Ограничивает центр камеры объединением кругов обзора (`allowVisionClamp`).
    fn clamp_to_vision(&mut self, vision: &[VisionArea]) {
        let (cx, cy) = clamp_point_to_vision(self.x, self.y, vision);
        self.x = cx;
        self.y = cy;
    }
}

/// Проецирует мировую точку `(x, y)` внутрь ближайшего круга обзора (если точка уже внутри — без изменений).
fn clamp_point_to_vision(x: f32, y: f32, vision: &[VisionArea]) -> (f32, f32) {
    if vision.is_empty() {
        return (x, y);
    }
    let mut best_excess = f32::INFINITY;
    let mut best_proj = (x, y);

    for circle in vision {
        let dx = x - circle.x;
        let dy = y - circle.y;
        let dist = dx.hypot(dy);
        if dist <= circle.radius {
            return (x, y);
        }
        let excess = dist - circle.radius;
        if excess < best_excess {
            best_excess = excess;
            let scale = circle.radius / dist;
            best_proj = (circle.x + dx * scale, circle.y + dy * scale);
        }
    }

    best_proj
}
