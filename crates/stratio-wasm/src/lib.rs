//! Браузерный WASM-мост Stratio (`stratio-wasm`).
//! Опирается на docs/client_and_controls.md §1 (типизированный мост через wasm-bindgen)
//! и docs/roadmap.md (Этап A.2 — `ClientApp`, камера `База` и аксиальная сетка).

mod camera;
mod input;

use std::f32::consts::{FRAC_PI_3, FRAC_PI_6};
use stratio_core::BalanceConfig;
use stratio_core::grid::{axial_to_pixel, pixel_to_axial};
use wasm_bindgen::prelude::wasm_bindgen;

use camera::Camera;
use input::PointerTracker;

#[wasm_bindgen]
impl ClientApp {
    /// Создаёт главный контроллер клиента: один раз при старте парсит `balance/world.toml`
    /// через `BalanceConfig::embedded()` и ставит камеру `База` на Ядро `(0, 0)`.
    ///
    /// Атрибут `#[wasm_bindgen(constructor)]` позволяет вызывать его в TS как `new ClientApp(w, h)`.
    #[wasm_bindgen(constructor)]
    pub fn new(view_w: f32, view_h: f32) -> Self {
        Self {
            balance: BalanceConfig::embedded(),
            camera: Camera::new(view_w, view_h),
            pointer: PointerTracker::new(),
        }
    }

    /// Возвращает базовую геометрию арены и радиус обзора Ядра Lv1 из уже загруженного `self.balance`.
    pub fn arena_config(&self) -> ArenaConfig {
        let world = &self.balance.world;
        ArenaConfig {
            hex_size: world.hex_size,
            ring1_radius: world.ring1_radius,
            ring2_radius: world.ring2_radius,
            map_radius: world.map_radius,
            vision_radius: self.vision_radius(),
        }
    }

    /// Возвращает координаты 6 вершин правильного pointy-top гекса (радиус `1.0`)
    /// в плоском массиве из 12 чисел `[x0, y0, x1, y1, ..., x5, y5]`.
    /// На границе WASM `Vec<f32>` автоматически превращается в `Float32Array`.
    pub fn unit_hex_vertices(&self) -> Vec<f32> {
        let mut vertices = Vec::with_capacity(12);

        // 6 вершин на окружности радиуса 1 с шагом 60° (FRAC_PI_3) и сдвигом -30° (-FRAC_PI_6),
        // чтобы острые вершины смотрели строго вверх (-Y) и вниз (+Y).
        for i in 0..6 {
            let angle = FRAC_PI_3 * (i as f32) - FRAC_PI_6;
            vertices.push(angle.cos());
            vertices.push(angle.sin());
        }

        vertices
    }

    /// Возвращает текущее экранное положение и масштаб мирового контейнера `world` для PixiJS.
    pub fn camera_view(&self) -> CameraView {
        let (offset_x, offset_y) = self.camera.world_screen_offset();
        CameraView {
            offset_x,
            offset_y,
            zoom: self.camera.zoom,
        }
    }

    /// Обновляет размер окна просмотра камеры при ресайзе браузера.
    pub fn resize(&mut self, view_w: f32, view_h: f32) {
        self.camera.set_viewport(view_w, view_h);
    }

    /// Зумит камеру к экранной точке курсора `(screen_x, screen_y)` в `factor` раз.
    pub fn zoom_at(&mut self, screen_x: f32, screen_y: f32, factor: f32) {
        let vision_radius = self.vision_radius();
        self.camera.zoom_at(screen_x, screen_y, factor, vision_radius);
    }

    /// Регистрирует нажатие мыши, пера или касание пальцем (`PointerEvent.pointerdown`).
    /// `pointer_type` передаётся напрямую из браузера (`"mouse"`, `"touch"`, `"pen"`).
    pub fn pointer_down(
        &mut self,
        pointer_id: i32,
        screen_x: f32,
        screen_y: f32,
        pointer_type: &str,
    ) {
        self.pointer
            .on_down(pointer_id, screen_x, screen_y, pointer_type);
    }

    /// Передаёт движение указателя в трекер жестов.
    /// Возвращает `true`, если жест (1-пальцевый пан или 2-пальцевый `pinch-zoom`) изменил камеру.
    pub fn pointer_move(&mut self, pointer_id: i32, screen_x: f32, screen_y: f32) -> bool {
        let vision_radius = self.vision_radius();
        self.pointer.on_move(
            pointer_id,
            screen_x,
            screen_y,
            &mut self.camera,
            vision_radius,
        )
    }

    /// Завершает нажатие/касание (`PointerEvent.pointerup`).
    pub fn pointer_up(&mut self, pointer_id: i32) {
        self.pointer.on_up(pointer_id);
    }

    /// Отменяет касание, прерванное системой или браузером (`PointerEvent.pointercancel`).
    pub fn pointer_cancel(&mut self, pointer_id: i32) {
        self.pointer.on_cancel(pointer_id);
    }

    /// Возвращает камеру в центр Ядра `(0, 0)` (клавиша `Space` / кнопка `База`).
    pub fn reset_to_base(&mut self) {
        self.camera.reset_to_base();
    }

    /// Переводит экранные координаты курсора `(screen_x, screen_y)` в ближайший целый гекс сетки.
    /// И перевод экран → мир, и аксиальная математика выполняются строго в Rust.
    pub fn hover_hex_at(&self, screen_x: f32, screen_y: f32) -> HexSnap {
        let (world_x, world_y) = self.camera.screen_to_world(screen_x, screen_y);
        let hex_size = self.balance.world.hex_size;
        let coord = pixel_to_axial(world_x, world_y, hex_size);
        let (center_x, center_y) = axial_to_pixel(coord, hex_size);

        HexSnap {
            q: coord.q,
            r: coord.r,
            center_x,
            center_y,
        }
    }

    /// Внутренний расчёт радиуса обзора Ядра Lv1 (`zone_base_radius + base_vision_extra`).
    fn vision_radius(&self) -> f32 {
        self.balance.world.zone_base_radius + self.balance.world.base_vision_extra
    }
}

/// Главный объект состояния браузерного клиента (аналог контроллера состояния в Dart).
/// Хранит распарсенный один раз при старте `BalanceConfig`, камеру и трекер указателей.
#[wasm_bindgen]
pub struct ClientApp {
    balance: BalanceConfig,
    camera: Camera,
    pointer: PointerTracker,
}

/// Типизированная структура параметров арены для первичной отрисовки в PixiJS.
#[wasm_bindgen]
pub struct ArenaConfig {
    /// Радиус описанной окружности одного гекса в мировых пикселях.
    pub hex_size: f32,
    /// Радиус Кольца 1 от центра арены `(0, 0)`.
    pub ring1_radius: f32,
    /// Радиус Кольца 2 от центра арены `(0, 0)`.
    pub ring2_radius: f32,
    /// Внешний радиус Кольца 3 и всей арены.
    pub map_radius: f32,
    /// Радиус обзора Ядра Lv1 (`zone_base_radius + base_vision_extra`), граница `allowVisionClamp`.
    pub vision_radius: f32,
}

/// Готовые параметры трансформации контейнера `world` в PixiJS (`world.position` и `world.scale`).
#[wasm_bindgen]
pub struct CameraView {
    /// Экранный сдвиг контейнера `world` по X (`view_w / 2 - cam.x * zoom`).
    pub offset_x: f32,
    /// Экранный сдвиг контейнера `world` по Y (`view_h / 2 - cam.y * zoom`).
    pub offset_y: f32,
    /// Текущий масштаб камеры (`0.55..=1.85`).
    pub zoom: f32,
}

/// Результат привязки курсора к ближайшему гексу сетки для отрисовки подсветки (hover).
#[wasm_bindgen]
pub struct HexSnap {
    /// Аксиальная координата `q` гекса под курсором.
    pub q: i32,
    /// Аксиальная координата `r` гекса под курсором.
    pub r: i32,
    /// Мировая координата X центра этого гекса.
    pub center_x: f32,
    /// Мировая координата Y центра этого гекса.
    pub center_y: f32,
}
