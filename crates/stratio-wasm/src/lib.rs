//! Браузерный WASM-мост Stratio (`stratio-wasm`).
//! Опирается на docs/client_and_controls.md §1 (типизированный мост через wasm-bindgen)
//! и docs/roadmap.md (Этап A.2 — `ClientApp`, камера `База` и аксиальная сетка).

mod camera;
mod input;
mod net;

use stratio_core::BalanceConfig;
use stratio_core::building::{self, BaseGrid, BuildingKind, SlotId};
use stratio_core::economy::{self, EconomyState};
use stratio_core::grid::{self, ALL_RHOMBUSES, AxialCoord, Rhombus};
use wasm_bindgen::prelude::wasm_bindgen;

use camera::Camera;
use input::{BrushState, HotkeyState, PointerTracker};
use net::NetClient;

/// Верхний предел шага времени `dt` одного кадра (`100` мс по docs/client_and_controls.md §1),
/// чтобы после возврата из фоновой вкладки камера не «улетала» за один гигантский шаг.
const MAX_FRAME_DT_SEC: f32 = 0.1;
/// Внешний буфер вокруг открытых гексов базы (`+1.5` гекса по docs/client_and_controls.md §5):
/// радиус самого гекса (`1.0`) + буфер (`1.5`) = `2.5 * hex_size`.
const BASE_BUFFER_HEX_MULT: f32 = 2.5;
/// Максимальный шаг интерполяции свайпа в долях `hex_size` (`< 0.5`, чтобы не перепрыгивать слоты).
const BRUSH_STEP_HEX_MULT: f32 = 0.45;
/// Битовые флаги возврата `pointer_move`: `1` — изменилась камера, `2` — изменилась база.
const MOVE_CAMERA_CHANGED: u8 = 1;
const MOVE_BASE_CHANGED: u8 = 2;

/// Текущий активный инструмент игрока (docs/client_and_controls.md §5).
#[derive(Clone, Copy, PartialEq, Eq)]
enum ActiveTool {
    /// Нейтральный режим (`Esc`): подсветка скрыта, клик ничего не делает.
    None,
    /// Стройка выбранного вида модуля (`1–5`).
    Build(BuildingKind),
    /// Улучшение модуля на `+1` уровень (`U`).
    Upgrade,
    /// Запуск плавного ремонта повреждённого модуля (`R`).
    Repair,
    /// Добровольная продажа модуля с BFS-каскадом (`X`).
    Sell,
}

/// Главный объект состояния браузерного клиента (аналог контроллера состояния в Dart).
/// Хранит распарсенный один раз при старте `BalanceConfig`, камеру, указатели, хоткеи и позицию курсора.
#[wasm_bindgen]
pub struct ClientApp {
    balance: BalanceConfig,
    base: BaseGrid,
    /// Мировая позиция центра Ядра своей базы (`(0, 0)` в локальной песочнице, Кольцо 1 в онлайне).
    base_origin: (f32, f32),
    economy: EconomyState,
    active_tool: ActiveTool,
    camera: Camera,
    pointer: PointerTracker,
    brush: BrushState,
    hotkeys: HotkeyState,
    net: NetClient,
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
            base_origin: (0.0, 0.0),
            economy,
            active_tool: ActiveTool::Build(BuildingKind::Generator),
            camera: Camera::new(view_w, view_h),
            pointer: PointerTracker::new(),
            brush: BrushState::new(),
            hotkeys: HotkeyState::new(),
            net: NetClient::new(),
            last_cursor: None,
        }
    }

    /// Включает онлайн-режим и формирует стартовый пакет `ClientMsg::Join` в очереди `outbox`.
    pub fn enable_online(&mut self, nickname: &str) {
        self.net.start_online(nickname);
    }

    /// Забирает следующий бинарный пакет для отправки в WebSocket (`undefined` в TS, если очередь пуста).
    pub fn take_outgoing(&mut self) -> Option<Vec<u8>> {
        self.net.take_outgoing()
    }

    /// Кодирует пакет `ClientMsg::Ping` с клиентской меткой времени `now_ms`.
    pub fn build_ping_packet(&self, now_ms: u32) -> Vec<u8> {
        NetClient::build_ping(now_ms)
    }

    /// Принимает входящий бинарный пакет `ServerMsg` от игровой ноды `stratio-game`.
    /// Возвращает `true`, если нужно перерисовать базу и обновить камеру.
    pub fn on_server_packet(&mut self, bytes: &[u8], now_ms: u32) -> bool {
        self.net.on_server_packet(
            bytes,
            now_ms,
            &mut self.base,
            &mut self.economy,
            &mut self.base_origin,
            &mut self.camera,
            &self.balance,
        )
    }

    /// Возвращает последний измеренный пинг (RTT в мс) или `-1`, если замера ещё не было.
    pub fn rtt_ms(&self) -> i32 {
        self.net.rtt_ms()
    }

    /// Забирает последнюю ошибку от сервера (`ActionError`), если она пришла.
    pub fn take_last_error(&mut self) -> Option<String> {
        self.net.take_last_error()
    }

    /// Сбрасывает сетевое состояние клиента при обрыве WebSocket (`ws.close`).
    pub fn on_disconnect(&mut self) {
        self.net.on_disconnect();
    }

    /// Возвращает базовую геометрию арены, радиус обзора Ядра Lv1 и окружность Вельцля по `open_hexes`.
    pub fn arena_config(&self) -> ArenaConfig {
        let world = &self.balance.world;
        let welzl = grid::open_hexes_enclosing_circle(self.base.open_hexes(), world.hex_size);
        let (bx, by) = self.base_origin;
        ArenaConfig {
            hex_size: world.hex_size,
            ring1_radius: world.ring1_radius,
            ring2_radius: world.ring2_radius,
            map_radius: world.map_radius,
            vision_radius: self.vision_radius(),
            welzl_x: bx + welzl.x,
            welzl_y: by + welzl.y,
            welzl_radius: welzl.radius,
        }
    }

    /// Возвращает мировые центры всех открытых гексов своей базы (`open_hexes`)
    /// в плоском массиве `[x0, y0, x1, y1, ...]` для отрисовки строительной сетки.
    pub fn open_hex_centers(&self) -> Vec<f32> {
        let hex_size = self.balance.world.hex_size;
        let (bx, by) = self.base_origin;
        let open_hexes = self.base.open_hexes();
        let mut centers = Vec::with_capacity(open_hexes.len() * 2);

        for &coord in open_hexes {
            let (cx, cy) = grid::axial_to_pixel(coord, hex_size);
            centers.push(bx + cx);
            centers.push(by + cy);
        }

        centers
    }

    /// Возвращает список всех видимых модулей на арене (своей базы и чужих баз) для отрисовки в PixiJS.
    pub fn buildings(&self) -> Vec<BuildingView> {
        let hex_size = self.balance.world.hex_size;
        let (bx, by) = self.base_origin;
        let mut list = Vec::with_capacity(self.base.buildings().len());

        for (&slot, building) in self.base.buildings() {
            let (cx, cy) = grid::axial_to_pixel(slot.coord(), hex_size);
            list.push(BuildingView {
                kind: building_kind_code(building.kind),
                center_x: bx + cx,
                center_y: by + cy,
                rhombus: slot_rhombus_code(slot),
            });
        }

        for other in self.net.other_bases() {
            for b in &other.buildings {
                let Some(slot) = net::decode_slot(b.slot) else {
                    continue;
                };
                let (cx, cy) = grid::axial_to_pixel(slot.coord(), hex_size);
                list.push(BuildingView {
                    kind: building_kind_code(net::decode_kind(b.kind)),
                    center_x: other.x + cx,
                    center_y: other.y + cy,
                    rhombus: slot_rhombus_code(slot),
                });
            }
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
    ///
    /// - `button` — кнопка мыши из браузера (`0` = ЛКМ/тач, `1` = СКМ, `2` = ПКМ).
    /// - Если ЛКМ/1-й палец нажаты при активном инструменте внутри буфера `+1.5` гекса,
    ///   запускается свайп-штрих и действие сразу применяется к стартовому слоту.
    /// - Появление 2-го пальца или ПКМ/СКМ немедленно прерывает штрих ради пинча/пана.
    /// - Возвращает `true`, если база изменилась и нужно перерисовать слои базы.
    pub fn pointer_down(
        &mut self,
        pointer_id: i32,
        screen_x: f32,
        screen_y: f32,
        pointer_type: &str,
        button: i16,
    ) -> bool {
        self.last_cursor = Some((screen_x, screen_y));
        self.pointer
            .on_down(pointer_id, screen_x, screen_y, pointer_type);

        // 2-й палец (пинч) или ПКМ/СКМ (пан/отмена) всегда прерывают штрих инструмента.
        if self.pointer.active_count() > 1 || button != 0 || self.active_tool == ActiveTool::None {
            self.brush.cancel();
            return false;
        }

        let (world_x, world_y) = self.camera.screen_to_world(screen_x, screen_y);
        if !self.is_inside_base_buffer(world_x, world_y) {
            return false;
        }

        self.brush.start(pointer_id, world_x, world_y);
        self.apply_tool_at_world(world_x, world_y, true)
    }

    /// Передаёт движение указателя в кисть (если идёт штрих) либо в трекер камеры (пан/пинч).
    /// Возвращает битовую маску: `1` — сдвинулась камера, `2` — изменилась база (можно оба бита).
    pub fn pointer_move(&mut self, pointer_id: i32, screen_x: f32, screen_y: f32) -> u8 {
        self.last_cursor = Some((screen_x, screen_y));

        // Если этот указатель ведёт 1-пальцевый штрих — интерполируем отрезок шагом `< R_hex / 2`.
        if self.pointer.active_count() == 1 && self.brush.is_active_for(pointer_id) {
            let (world_x, world_y) = self.camera.screen_to_world(screen_x, screen_y);
            let max_step = self.balance.world.hex_size * BRUSH_STEP_HEX_MULT;
            let points = self.brush.sample_segment(world_x, world_y, max_step);

            let mut base_changed = false;
            for (px, py) in points {
                if self.apply_tool_at_world(px, py, false) {
                    base_changed = true;
                }
            }
            return if base_changed { MOVE_BASE_CHANGED } else { 0 };
        }

        let vision_radius = self.vision_radius();
        let camera_changed = self.pointer.on_move(
            pointer_id,
            screen_x,
            screen_y,
            &mut self.camera,
            vision_radius,
        );
        if camera_changed { MOVE_CAMERA_CHANGED } else { 0 }
    }

    /// Завершает нажатие/касание (`PointerEvent.pointerup`).
    /// - Если шёл штрих — просто завершает его (действия уже применены в `pointer_down`/`pointer_move`).
    /// - Если был короткий клик/тап вне буфера базы или короткий ПКМ — отменяет активный инструмент.
    pub fn pointer_up(&mut self, pointer_id: i32) {
        let was_brush = self.brush.finish_if(pointer_id);
        let click_pos = self.pointer.on_up(pointer_id);

        if !was_brush && click_pos.is_some() {
            self.active_tool = ActiveTool::None;
        }
    }

    /// Отменяет касание, прерванное системой или браузером (`pointercancel`).
    pub fn pointer_cancel(&mut self, pointer_id: i32) {
        self.brush.finish_if(pointer_id);
        self.pointer.on_cancel(pointer_id);
    }

    /// Сбрасывает сохранённую позицию курсора при уходе мыши за пределы канваса (`pointerleave`).
    pub fn pointer_leave(&mut self) {
        self.last_cursor = None;
    }

    /// Обрабатывает нажатие клавиши (`KeyboardEvent.code`).
    /// Клавиши `1–5` выбирают стройку, `U/R/X` — апгрейд/ремонт/продажу, `Esc` — нейтральный режим;
    /// остальные уходят в управление камерой.
    /// Возвращает `true`, если нужно подавить дефолтное поведение браузера и обновить камеру.
    pub fn key_down(&mut self, code: &str) -> bool {
        match code {
            "Digit1" => {
                self.active_tool = ActiveTool::Build(BuildingKind::Generator);
                false
            }
            "Digit2" => {
                self.active_tool = ActiveTool::Build(BuildingKind::Turret);
                false
            }
            "Digit3" => {
                self.active_tool = ActiveTool::Build(BuildingKind::Barracks);
                false
            }
            "Digit4" => {
                self.active_tool = ActiveTool::Build(BuildingKind::Node);
                false
            }
            "Digit5" => {
                self.active_tool = ActiveTool::Build(BuildingKind::Engine);
                false
            }
            "KeyU" => {
                self.active_tool = ActiveTool::Upgrade;
                false
            }
            "KeyR" => {
                self.active_tool = ActiveTool::Repair;
                false
            }
            "KeyX" => {
                self.active_tool = ActiveTool::Sell;
                false
            }
            "Escape" => {
                self.active_tool = ActiveTool::None;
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
    /// Ограничивает `dt_sec <= 0.1` с, тикает локальную симуляцию (в оффлайне) и двигает камеру по `WASD`.
    /// Возвращает `true`, если камера сдвинулась в этом кадре.
    pub fn tick_frame(&mut self, dt_sec: f32) -> bool {
        let dt = dt_sec.clamp(0.0, MAX_FRAME_DT_SEC);
        if !self.net.is_online() {
            self.economy.step_income(&self.base, &self.balance, dt);
            building::step_repairs(&mut self.base, dt);
            building::step_ruins(&mut self.base, dt);
        }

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

    /// Пересчитывает ближайший слот под курсором для активного инструмента.
    /// В нейтральном режиме (`ActiveTool::None`) возвращает `None` — подсветка скрыта.
    pub fn hover_hex(&self) -> Option<HexSnap> {
        if self.active_tool == ActiveTool::None {
            return None;
        }
        let Some((screen_x, screen_y)) = self.last_cursor else {
            return None;
        };

        let (world_x, world_y) = self.camera.screen_to_world(screen_x, screen_y);
        let slot = self.slot_at_world(world_x, world_y, true);
        let coord = slot.coord();
        let hex_size = self.balance.world.hex_size;
        let (cx, cy) = grid::axial_to_pixel(coord, hex_size);
        let (bx, by) = self.base_origin;

        Some(HexSnap {
            q: coord.q,
            r: coord.r,
            rhombus: slot_rhombus_code(slot),
            can_place: self.can_apply_tool(slot),
            center_x: bx + cx,
            center_y: by + cy,
        })
    }

    /// Применяет текущий инструмент к мировой точке `(world_x, world_y)` с учётом `processed_in_stroke`.
    /// В онлайн-режиме делает локальный предикт и сразу ставит сетевой пакет в очередь `outbox`.
    fn apply_tool_at_world(&mut self, world_x: f32, world_y: f32, smart_rhombus: bool) -> bool {
        if self.active_tool == ActiveTool::None {
            return false;
        }

        let slot = self.slot_at_world(world_x, world_y, smart_rhombus);
        // Каждый слот обрабатывается максимум один раз за один непрерывный штрих.
        if !self.brush.mark_processed(slot) {
            return false;
        }

        match self.active_tool {
            ActiveTool::None => false,
            ActiveTool::Build(kind) => {
                let ok =
                    building::build(&mut self.base, &mut self.economy, slot, kind, &self.balance);
                if ok {
                    self.net.queue_build(slot, kind);
                }
                ok
            }
            ActiveTool::Upgrade => {
                let ok = building::upgrade(&mut self.base, &mut self.economy, slot, &self.balance);
                if ok {
                    self.net.queue_upgrade(slot);
                }
                ok
            }
            ActiveTool::Repair => {
                let ok =
                    building::start_repair(&mut self.base, &mut self.economy, slot, &self.balance);
                if ok {
                    self.net.queue_repair(slot);
                }
                ok
            }
            ActiveTool::Sell => {
                let ok = building::sell(&mut self.base, &mut self.economy, slot, &self.balance);
                if ok {
                    self.net.queue_sell(slot);
                }
                ok
            }
        }
    }

    /// Проверяет, лежит ли мировая точка `(world_x, world_y)` внутри зоны своей базы + внешний буфер `+1.5` гекса.
    fn is_inside_base_buffer(&self, world_x: f32, world_y: f32) -> bool {
        let hex_size = self.balance.world.hex_size;
        let max_dist = hex_size * BASE_BUFFER_HEX_MULT;
        let local_x = world_x - self.base_origin.0;
        let local_y = world_y - self.base_origin.1;

        for &coord in self.base.open_hexes() {
            let (cx, cy) = grid::axial_to_pixel(coord, hex_size);
            if (local_x - cx).hypot(local_y - cy) <= max_dist {
                return true;
            }
        }
        false
    }

    /// Проверяет, допустимо ли применить текущий `active_tool` к слоту `slot` (для зелёной/красной подсветки).
    fn can_apply_tool(&self, slot: SlotId) -> bool {
        match self.active_tool {
            ActiveTool::None => false,
            ActiveTool::Build(kind) => {
                let cost = economy::build_cost(&self.base, kind, &self.balance);
                building::can_place(&self.base, slot, kind) && self.economy.can_afford(cost)
            }
            ActiveTool::Upgrade => {
                if !building::can_upgrade(&self.base, slot) {
                    return false;
                }
                let building = &self.base.buildings()[&slot];
                let cost = economy::upgrade_cost(building.kind, building.level + 1, &self.balance);
                self.economy.can_afford(cost)
            }
            ActiveTool::Repair => self.base.buildings().get(&slot).is_some_and(|b| {
                b.repair.is_none() && b.hp < b.max_hp && self.economy.energy > 0.0
            }),
            ActiveTool::Sell => self
                .base
                .buildings()
                .get(&slot)
                .is_some_and(|b| b.kind != BuildingKind::Hq),
        }
    }

    /// Переводит мировую точку в целевой слот (`Full` или `Rhombus`) своей базы для `active_tool`.
    /// Если `smart_rhombus == true`, для Генератора подбирает ближайший свободный валидный ромб в гексе.
    fn slot_at_world(&self, world_x: f32, world_y: f32, smart_rhombus: bool) -> SlotId {
        let hex_size = self.balance.world.hex_size;
        let local_x = world_x - self.base_origin.0;
        let local_y = world_y - self.base_origin.1;
        let coord = grid::pixel_to_axial(local_x, local_y, hex_size);

        match self.active_tool {
            ActiveTool::Build(kind) if kind.is_rhombus() => {
                let nearest = grid::nearest_rhombus(local_x, local_y, coord, hex_size);
                let primary = SlotId::Rhombus(coord, nearest);
                if !smart_rhombus || building::can_place(&self.base, primary, kind) {
                    return primary;
                }
                self.fallback_valid_rhombus(coord, kind).unwrap_or(primary)
            }
            ActiveTool::Build(_) | ActiveTool::None => SlotId::Full(coord),
            // В режимах Апгрейд / Ремонт / Продажа целимся в реально стоящий модуль:
            // если в гексе стоит целый модуль — берём его; иначе проверяем ближайший ромб-Генератор.
            ActiveTool::Upgrade | ActiveTool::Repair | ActiveTool::Sell => {
                let full_slot = SlotId::Full(coord);
                if self.base.has_building(full_slot) {
                    return full_slot;
                }
                let rhombus = grid::nearest_rhombus(local_x, local_y, coord, hex_size);
                let rhombus_slot = SlotId::Rhombus(coord, rhombus);
                if self.base.has_building(rhombus_slot) {
                    rhombus_slot
                } else {
                    full_slot
                }
            }
        }
    }

    /// Ищет первый свободный валидный ромб в гексе `coord`, если ближайший ромб уже занят.
    fn fallback_valid_rhombus(&self, coord: AxialCoord, kind: BuildingKind) -> Option<SlotId> {
        for &sector in &ALL_RHOMBUSES {
            let slot = SlotId::Rhombus(coord, sector);
            if building::can_place(&self.base, slot, kind) {
                return Some(slot);
            }
        }
        None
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
