//! Браузерный WASM-мост Stratio (`stratio-wasm`).
//! Опирается на docs/client_and_controls.md §1 (типизированный мост через wasm-bindgen)
//! и docs/roadmap.md (Этап A.2 — `ClientApp`, камера `База` и аксиальная сетка).

mod camera;
mod input;

use stratio_core::BalanceConfig;
use stratio_core::building::{self, BaseGrid, BuildingKind, SlotId};
use stratio_core::economy::{self, EconomyState};
use stratio_core::grid::{self, Rhombus};
use wasm_bindgen::prelude::wasm_bindgen;

use camera::Camera;
use input::{HotkeyState, PointerTracker};

/// Верхний предел шага времени `dt` одного кадра (`100` мс по docs/client_and_controls.md §1),
/// чтобы после возврата из фоновой вкладки камера не «улетала» за один гигантский шаг.
const MAX_FRAME_DT_SEC: f32 = 0.1;

/// Главный объект состояния браузерного клиента (аналог контроллера состояния в Dart).
/// Хранит распарсенный один раз при старте `BalanceConfig`, камеру, указатели, хоткеи и позицию курсора.
#[wasm_bindgen]
pub struct ClientApp {
    balance: BalanceConfig,
    base: BaseGrid,
    economy: EconomyState,
    selected_build: BuildingKind,
    camera: Camera,
    pointer: PointerTracker,
    hotkeys: HotkeyState,
    /// Последние экранные координаты курсора внутри канваса (`None`, если курсор ушёл за пределы).
    last_cursor: Option<(f32, f32)>,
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
    /// Центр X минимальной окружности Вельцля по `open_hexes`.
    pub welzl_x: f32,
    /// Центр Y минимальной окружности Вельцля по `open_hexes`.
    pub welzl_y: f32,
    /// Радиус минимальной окружности Вельцля по `open_hexes` (база для `R_dock` и патруля).
    pub welzl_radius: f32,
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

/// Результат привязки курсора к ближайшему слоту базы для подсветки (hover).
#[wasm_bindgen]
pub struct HexSnap {
    /// Аксиальная координата `q` гекса под курсором.
    pub q: i32,
    /// Аксиальная координата `r` гекса под курсором.
    pub r: i32,
    /// Индекс ромба (`0`, `1` или `2`) для Генератора, либо `-1` для целого гекса (`Full`).
    pub rhombus: i8,
    /// `true`, если в этот слот сейчас можно поставить выбранный модуль по правилам `can_place`.
    pub can_place: bool,
    /// Мировая координата X центра этого гекса.
    pub center_x: f32,
    /// Мировая координата Y центра этого гекса.
    pub center_y: f32,
}

/// Типизированное описание одного построенного модуля базы для отрисовки в PixiJS.
#[wasm_bindgen]
pub struct BuildingView {
    /// Числовой код вида модуля: `0` Ядро, `1` Генератор, `2` Турель, `3` Казарма, `4` Узел, `5` Движок.
    pub kind: u8,
    /// Мировая координата X центра гекса, в котором стоит модуль.
    pub center_x: f32,
    /// Мировая координата Y центра гекса, в котором стоит модуль.
    pub center_y: f32,
    /// Индекс ромба (`0`, `1` или `2`) для Генератора, либо `-1` для целого гекса (`Full`).
    pub rhombus: i8,
}

#[wasm_bindgen]
impl ClientApp {
    /// Создаёт главный контроллер клиента: один раз при старте парсит `balance/world.toml`
    /// через `BalanceConfig::embedded()` и ставит камеру `База` на Ядро `(0, 0)`.
    ///
    /// Атрибут `#[wasm_bindgen(constructor)]` позволяет вызывать его в TS как `new ClientApp(w, h)`.
    #[wasm_bindgen(constructor)]
    pub fn new(view_w: f32, view_h: f32) -> Self {
        let balance = BalanceConfig::embedded();
        let base = BaseGrid::new(&balance);
        let economy = EconomyState::new(&balance);
        Self {
            balance,
            base,
            economy,
            selected_build: BuildingKind::Generator,
            camera: Camera::new(view_w, view_h),
            pointer: PointerTracker::new(),
            hotkeys: HotkeyState::new(),
            last_cursor: None,
        }
    }

    /// Возвращает базовую геометрию арены, радиус обзора Ядра Lv1 и окружность Вельцля по `open_hexes`.
    pub fn arena_config(&self) -> ArenaConfig {
        let world = &self.balance.world;
        let welzl = grid::open_hexes_enclosing_circle(self.base.open_hexes(), world.hex_size);
        ArenaConfig {
            hex_size: world.hex_size,
            ring1_radius: world.ring1_radius,
            ring2_radius: world.ring2_radius,
            map_radius: world.map_radius,
            vision_radius: self.vision_radius(),
            welzl_x: welzl.x,
            welzl_y: welzl.y,
            welzl_radius: welzl.radius,
        }
    }

    /// Возвращает мировые центры всех открытых гексов базы (`open_hexes`)
    /// в плоском массиве `[x0, y0, x1, y1, ...]` для отрисовки строительной сетки.
    pub fn open_hex_centers(&self) -> Vec<f32> {
        let hex_size = self.balance.world.hex_size;
        let open_hexes = self.base.open_hexes();
        let mut centers = Vec::with_capacity(open_hexes.len() * 2);

        for &coord in open_hexes {
            let (cx, cy) = grid::axial_to_pixel(coord, hex_size);
            centers.push(cx);
            centers.push(cy);
        }

        centers
    }

    /// Возвращает список всех живых модулей базы для отрисовки в PixiJS.
    pub fn buildings(&self) -> Vec<BuildingView> {
        let hex_size = self.balance.world.hex_size;
        let mut list = Vec::with_capacity(self.base.buildings().len());

        for (&slot, building) in self.base.buildings() {
            let (center_x, center_y) = grid::axial_to_pixel(slot.coord(), hex_size);
            list.push(BuildingView {
                kind: building_kind_code(building.kind),
                center_x,
                center_y,
                rhombus: slot_rhombus_code(slot),
            });
        }

        list
    }

    /// Возвращает координаты 6 вершин правильного pointy-top гекса (радиус `1.0`)
    /// в плоском массиве из 12 чисел `[x0, y0, x1, y1, ..., x5, y5]`.
    /// На границе WASM `Vec<f32>` автоматически превращается в `Float32Array`.
    pub fn unit_hex_vertices(&self) -> Vec<f32> {
        let mut vertices = Vec::with_capacity(12);
        for i in 0..6 {
            let (vx, vy) = grid::unit_hex_vertex(i);
            vertices.push(vx);
            vertices.push(vy);
        }
        vertices
    }

    /// Возвращает 4 вершины одного из 3 фиксированных ромбов (`sector = 0, 1, 2`) в радиусе `1.0`
    /// в плоском массиве из 8 чисел `[x0, y0, x1, y1, x2, y2, x3, y3]`.
    pub fn unit_rhombus_vertices(&self, sector: u8) -> Vec<f32> {
        let rhombus = Rhombus::from_index(sector).unwrap_or(Rhombus::Sector0);
        grid::unit_rhombus_vertices(rhombus).to_vec()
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
        self.last_cursor = Some((screen_x, screen_y));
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
        self.last_cursor = Some((screen_x, screen_y));
        self.pointer
            .on_down(pointer_id, screen_x, screen_y, pointer_type);
    }

    /// Передаёт движение указателя в трекер жестов и обновляет позицию курсора для `hover_hex`.
    /// Возвращает `true`, если жест (1-пальцевый пан или 2-пальцевый `pinch-zoom`) изменил камеру.
    pub fn pointer_move(&mut self, pointer_id: i32, screen_x: f32, screen_y: f32) -> bool {
        self.last_cursor = Some((screen_x, screen_y));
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
    /// Если это был короткий клик/тап, пытается построить `selected_build` в слоте под курсором.
    /// Возвращает `true`, если модуль реально построен и нужно перерисовать базу.
    pub fn pointer_up(&mut self, pointer_id: i32) -> bool {
        let Some((screen_x, screen_y)) = self.pointer.on_up(pointer_id) else {
            return false;
        };

        let slot = self.slot_at_screen(screen_x, screen_y);
        building::build(
            &mut self.base,
            &mut self.economy,
            slot,
            self.selected_build,
            &self.balance,
        )
    }

    /// Отменяет касание, прерванное системой или браузером (`pointercancel`).
    pub fn pointer_cancel(&mut self, pointer_id: i32) {
        self.pointer.on_cancel(pointer_id);
    }

    /// Сбрасывает сохранённую позицию курсора при уходе мыши за пределы канваса (`pointerleave`).
    pub fn pointer_leave(&mut self) {
        self.last_cursor = None;
    }

    /// Обрабатывает нажатие клавиши (`KeyboardEvent.code`).
    /// Клавиши `1–5` выбирают модуль для стройки; остальные уходят в управление камерой.
    /// Возвращает `true`, если нужно подавить дефолтное поведение браузера и обновить камеру.
    pub fn key_down(&mut self, code: &str) -> bool {
        match code {
            "Digit1" => {
                self.selected_build = BuildingKind::Generator;
                false
            }
            "Digit2" => {
                self.selected_build = BuildingKind::Turret;
                false
            }
            "Digit3" => {
                self.selected_build = BuildingKind::Barracks;
                false
            }
            "Digit4" => {
                self.selected_build = BuildingKind::Node;
                false
            }
            "Digit5" => {
                self.selected_build = BuildingKind::Engine;
                false
            }
            _ => self.hotkeys.on_key_down(code, &mut self.camera),
        }
    }

    /// Обрабатывает отпускание клавиши (`KeyboardEvent.code`).
    pub fn key_up(&mut self, code: &str) {
        self.hotkeys.on_key_up(code);
    }

    /// Сбрасывает все зажатые клавиши при потере фокуса окна (`window.blur`).
    pub fn clear_keys(&mut self) {
        self.hotkeys.clear();
    }

    /// Покадровый шаг клиента (вызывается из `app.ticker` на 60–144 FPS).
    /// Ограничивает `dt_sec <= 0.1` с и двигает камеру по зажатым клавишам `WASD` / Стрелкам.
    /// Возвращает `true`, если камера сдвинулась в этом кадре.
    pub fn tick_frame(&mut self, dt_sec: f32) -> bool {
        let dt = dt_sec.clamp(0.0, MAX_FRAME_DT_SEC);
        self.economy.step_income(&self.base, &self.balance, dt);
        building::step_repairs(&mut self.base, dt);
        building::step_ruins(&mut self.base, dt);

        let Some((dir_x, dir_y)) = self.hotkeys.move_direction() else {
            return false;
        };

        // Как в прототипе (`controller.ts`): передаём `-dir * speed * dt` в `pan_by_screen`,
        // чтобы на любом зуме камера ехала с одинаковой экранной скоростью `camera_wasd_speed`.
        let step = self.balance.world.camera_wasd_speed * dt;
        let vision_radius = self.vision_radius();
        self.camera
            .pan_by_screen(-dir_x * step, -dir_y * step, vision_radius);
        true
    }

    /// Пересчитывает ближайший целый гекс под последней известной позицией курсора.
    /// Вызывается каждый кадр, чтобы подсветка не отставала при движении камеры с клавиатуры.
    /// На границе `wasm-bindgen` тип `Option<HexSnap>` превращается в `HexSnap | undefined` в TS.
    pub fn hover_hex(&self) -> Option<HexSnap> {
        let Some((screen_x, screen_y)) = self.last_cursor else {
            return None;
        };

        let slot = self.slot_at_screen(screen_x, screen_y);
        let coord = slot.coord();
        let hex_size = self.balance.world.hex_size;
        let (center_x, center_y) = grid::axial_to_pixel(coord, hex_size);
        let cost = economy::build_cost(&self.base, self.selected_build, &self.balance);
        let can_place = building::can_place(&self.base, slot, self.selected_build)
            && self.economy.can_afford(cost);

        Some(HexSnap {
            q: coord.q,
            r: coord.r,
            rhombus: slot_rhombus_code(slot),
            can_place,
            center_x,
            center_y,
        })
    }

    /// Переводит экранную точку в целевой слот (`Full` или `Rhombus`) для текущего `selected_build`.
    fn slot_at_screen(&self, screen_x: f32, screen_y: f32) -> SlotId {
        let (world_x, world_y) = self.camera.screen_to_world(screen_x, screen_y);
        let hex_size = self.balance.world.hex_size;
        let coord = grid::pixel_to_axial(world_x, world_y, hex_size);
        if self.selected_build.is_rhombus() {
            let rhombus = grid::nearest_rhombus(world_x, world_y, coord, hex_size);
            SlotId::Rhombus(coord, rhombus)
        } else {
            SlotId::Full(coord)
        }
    }

    /// Внутренний расчёт радиуса обзора Ядра Lv1 (`zone_base_radius + base_vision_extra`).
    fn vision_radius(&self) -> f32 {
        self.balance.world.zone_base_radius + self.balance.world.base_vision_extra
    }
}

/// Кодирует подслот для передачи через `wasm-bindgen`: `-1` для целого гекса, `0..=2` для ромба.
fn slot_rhombus_code(slot: SlotId) -> i8 {
    match slot {
        SlotId::Full(_) => -1,
        SlotId::Rhombus(_, sector) => sector as i8,
    }
}

/// Переводит `BuildingKind` в числовой код для передачи через `wasm-bindgen` в TypeScript.
fn building_kind_code(kind: BuildingKind) -> u8 {
    match kind {
        BuildingKind::Hq => 0,
        BuildingKind::Generator => 1,
        BuildingKind::Turret => 2,
        BuildingKind::Barracks => 3,
        BuildingKind::Node => 4,
        BuildingKind::Engine => 5,
    }
}
