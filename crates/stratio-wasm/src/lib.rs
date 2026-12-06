//! Тонкий фасад клиентского WebAssembly-ядра (`stratio-wasm`).
//!
//! Этот файл отвечает только за `#[wasm_bindgen]` FFI-границу с TypeScript,
//! маршрутизацию сетевых сообщений и обработку ввода, а тяжёлая логика вынесена
//! в специализированные подмодули:
//! - `camera.rs` — 2D-камера (зум в курсор, панорама, `screen_to_world`);
//! - `interp.rs` — буфер интерполяции снапшотов с оценкой джиттера;
//! - `predict.rs` — очередь `pending_cmds` и оптимистичный призрак стройки;
//! - `render_buf.rs` — упаковка плоских `Vec<f32>` буферов для PixiJS v8.

mod camera;
mod config;
mod interp;
mod predict;
mod render_buf;

use std::collections::VecDeque;

use camera::Camera;
use config::CameraConfig;
use interp::SnapshotBuffer;
use predict::{PendingCmd, Predictor};
use render_buf::RenderBuffers;
use stratio_core::{Building, economy, grid};
use stratio_protocol::{
    BalanceConfig, BuildingKind, ClientMsg, HexCoord, PROTOCOL_VERSION, PlayerId, ProjectileSnap,
    SelfState, ServerMsg, Slot, SlotAddr, decode_server_msg, encode_client_msg, hex::world_to_slot,
};
use wasm_bindgen::prelude::wasm_bindgen;

/// Автоматически вызывается при загрузке `.wasm` в браузере.
/// В dev-сборке перенаправляет Rust-паники в читаемый стектрейс в DevTools;
/// в release-сборке код под `#[cfg(debug_assertions)]` полностью вырезается.
#[wasm_bindgen(start)]
pub fn wasm_start() {
    #[cfg(debug_assertions)]
    console_error_panic_hook::set_once();
}

/// Активный инструмент в руках игрока (переключается клавишами `1..5` или кнопками HUD).
#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ToolMode {
    BuildGenerator = 0,
    BuildTurret = 1,
    Upgrade = 2,
    Repair = 3,
    Sell = 4,
}

impl ToolMode {
    fn from_u8(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::BuildGenerator),
            1 => Some(Self::BuildTurret),
            2 => Some(Self::Upgrade),
            3 => Some(Self::Repair),
            4 => Some(Self::Sell),
            _ => None,
        }
    }
}

/// Авторитарная раскладка одной базы, полученная по событию `ServerMsg::BaseLayout`.
struct ClientBaseLayout {
    player_id: PlayerId,
    buildings: Vec<Building>,
}

/// Главный класс клиентского ядра, экспортируемый в TypeScript через `wasm-bindgen`.
#[wasm_bindgen]
pub struct ClientApp {
    cfg: BalanceConfig,
    cam_cfg: CameraConfig,
    /// ID нашего игрока (приходит один раз в `ServerMsg::Welcome`).
    self_player_id: Option<PlayerId>,
    /// Длительность одного тика сервера в мс (`50.0` при `20 Гц`).
    tick_ms: f64,
    /// Монотонный счётчик `seq` для исходящих команд игрока.
    next_seq: u32,
    tool: ToolMode,
    /// Последнее авторитарное состояние Энергии с сервера.
    self_state: SelfState,
    /// Кэш раскладок всех видимых баз (обновляется только при приходе `BaseLayout`).
    layouts: Vec<ClientBaseLayout>,
    /// Летящие снаряды из последнего снапшота и момент его прихода (для плавной экстраполяции).
    last_projectiles: Vec<ProjectileSnap>,
    last_snap_ms: f64,
    /// Состояние экрана поражения (`ServerMsg::GameOver`).
    is_game_over: bool,
    game_over_score: u32,
    predictor: Predictor,
    snapshots: SnapshotBuffer,
    /// Очередь сериализованных `postcard`-пакетов на отправку в WebSocket.
    outgoing: VecDeque<Vec<u8>>,
    /// Состояние периодического `Ping`/`Pong` для замера RTT.
    last_ping_sent_ms: f64,
    rtt_ms: f32,
    now_ms: f64,
    /// Последние экранные координаты курсора для расчёта превью под мышью.
    cursor_x: f32,
    cursor_y: f32,
    has_cursor: bool,
    /// Экранная точка нажатия ПКМ — нужна, чтобы отличать короткий ПКМ-клик (фокус)
    /// от перетаскивания камеры правой кнопкой мыши.
    rmb_down_pos: Option<(f32, f32)>,
    camera: Camera,
    /// Флаг однократной автоцентровки камеры на своём Ядре при первом спавне.
    camera_centered: bool,
    bufs: RenderBuffers,
}

#[wasm_bindgen]
impl ClientApp {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        let cfg = BalanceConfig::default_config();
        let cam_cfg = CameraConfig::default_config();
        let tick_ms = 1000.0 / f64::from(cfg.tick_rate_hz.max(1));
        Self {
            cfg,
            cam_cfg,
            self_player_id: None,
            tick_ms,
            next_seq: 1,
            tool: ToolMode::BuildGenerator,
            self_state: SelfState {
                energy: cfg.starting_energy,
                energy_cap: cfg.core.energy_cap,
                income_per_sec: cfg.core.income_per_sec,
                is_overcap: false,
                score: 0,
                focus_target: None,
            },
            layouts: Vec::new(),
            last_projectiles: Vec::new(),
            last_snap_ms: 0.0,
            is_game_over: false,
            game_over_score: 0,
            predictor: Predictor::new(),
            snapshots: SnapshotBuffer::new(cfg.net.max_snapshot_history),
            outgoing: VecDeque::new(),
            last_ping_sent_ms: -cfg.net.ping_interval_ms,
            rtt_ms: 0.0,
            now_ms: 0.0,
            cursor_x: 0.0,
            cursor_y: 0.0,
            has_cursor: false,
            rmb_down_pos: None,
            camera: Camera::new(&cam_cfg),
            camera_centered: false,
            bufs: RenderBuffers::new(cam_cfg.default_zoom),
        }
    }

    /// Вызывается из `net.ts` при открытии WebSocket: сбрасывает прошлое состояние и шлёт `Join`.
    pub fn on_ws_open(&mut self) {
        self.send_join();
    }

    /// Принимает сырой бинарный пакет от сервера, декодирует `postcard` и обновляет состояние.
    pub fn on_ws_bytes(&mut self, bytes: &[u8], now_ms: f64) {
        if now_ms.is_finite() {
            self.now_ms = now_ms;
        }
        let Ok(msg) = decode_server_msg(bytes) else {
            return;
        };

        match msg {
            ServerMsg::Welcome {
                player_id,
                tick_rate_hz,
            } => {
                self.self_player_id = Some(player_id);
                self.is_game_over = false;
                self.camera_centered = false;
                self.predictor.clear();
                self.tick_ms = 1000.0 / f64::from(tick_rate_hz.max(1));
            }
            ServerMsg::BaseLayout {
                player_id,
                layout_version: _,
                buildings,
            } => {
                // Преобразуем сетевые элементы `BaseLayout` во внутренние `Building` ядра,
                // чтобы дальше передавать их напрямую в `stratio_core::grid::check_placement`.
                let converted: Vec<Building> = buildings
                    .into_iter()
                    .map(|item| Building {
                        addr: item.addr,
                        kind: item.kind,
                        level: item.level,
                        hp: item.hp,
                        max_hp: item.max_hp,
                        repairing: item.repairing,
                        cooldown_left: 0.0,
                    })
                    .collect();

                if let Some(existing) = self.layouts.iter_mut().find(|l| l.player_id == player_id) {
                    existing.buildings = converted;
                } else {
                    self.layouts.push(ClientBaseLayout {
                        player_id,
                        buildings: converted,
                    });
                }
            }
            ServerMsg::Snapshot {
                tick: _,
                last_ack_seq,
                self_state,
                bases,
                hp_updates,
                projectiles,
            } => {
                // 1. Сверяем локальный предикт: выкидываем команды, уже обработанные сервером.
                self.predictor.ack(last_ack_seq);
                // 2. Сохраняем свежую серверную Энергию/лимит/доход/очки/фокус.
                self.self_state = self_state;
                self.last_projectiles = projectiles;
                self.last_snap_ms = self.now_ms;

                // 3. Применяем точечные обновления HP только для повреждённых/чинящихся зданий.
                for upd in hp_updates {
                    if let Some(layout) = self
                        .layouts
                        .iter_mut()
                        .find(|l| l.player_id == upd.player_id)
                        && let Some(b) = layout.buildings.iter_mut().find(|b| b.addr == upd.addr)
                    {
                        b.hp = upd.hp;
                        b.repairing = upd.repairing;
                    }
                }

                // 4. Убираем из кеша раскладки игроков, которые уже вышли из комнаты.
                self.layouts
                    .retain(|l| bases.iter().any(|b| b.player_id == l.player_id));

                // 5. Однократно наводим камеру на собственное Ядро при первом появлении базы.
                if !self.camera_centered
                    && let Some(self_id) = self.self_player_id
                    && let Some(my_base) = bases.iter().find(|b| b.player_id == self_id)
                {
                    self.camera.x = my_base.x;
                    self.camera.y = my_base.y;
                    self.camera_centered = true;
                }

                // 6. Кладём снапшот в кольцевой буфер интерполяции.
                self.snapshots
                    .push(self.now_ms, bases, self.tick_ms, &self.cfg.net);
            }
            ServerMsg::GameOver {
                killer_id: _,
                final_score,
            } => {
                self.is_game_over = true;
                self.game_over_score = final_score;
                self.self_player_id = None;
                self.self_state.focus_target = None;
                self.predictor.clear();
                self.last_projectiles.clear();
            }
            ServerMsg::Pong { client_ms } => {
                // `wrapping_sub` безопасно переживает переполнение `u32` (каждые ~49 дней).
                let current_ms = self.now_ms.max(0.0) as u32;
                let sample = current_ms.wrapping_sub(client_ms) as f32;
                if self.rtt_ms <= 0.0 {
                    self.rtt_ms = sample;
                } else {
                    let alpha = self.cfg.net.rtt_ema_alpha;
                    self.rtt_ms = self.rtt_ms * (1.0 - alpha) + sample * alpha;
                }
            }
        }
    }

    /// Отдаёт следующий исходящий пакет для отправки в WebSocket (`undefined`, если очередь пуста).
    pub fn take_outgoing_bytes(&mut self) -> Option<Vec<u8>> {
        self.outgoing.pop_front()
    }

    /// Нажатие кнопки мыши: ЛКМ (`0`) применяет инструмент, СКМ/ПКМ (`1`/`2`) двигает камеру.
    pub fn on_pointer_down(&mut self, x: f32, y: f32, button: u8) {
        if !x.is_finite() || !y.is_finite() {
            return;
        }
        self.cursor_x = x;
        self.cursor_y = y;
        self.has_cursor = true;

        match button {
            0 => self.handle_primary_click(x, y),
            1 => self.camera.begin_pan(x, y),
            2 => {
                self.rmb_down_pos = Some((x, y));
                self.camera.begin_pan(x, y);
            }
            _ => {}
        }
    }

    /// Перемещение мыши: запоминает курсор для превью и двигает камеру при панорамировании.
    pub fn on_pointer_move(&mut self, x: f32, y: f32) {
        if !x.is_finite() || !y.is_finite() {
            return;
        }
        self.cursor_x = x;
        self.cursor_y = y;
        self.has_cursor = true;
        self.camera.drag_pan(x, y);
    }

    /// Отпускание кнопки мыши: завершает панорамирование.
    /// Если ПКМ была отпущена почти в той же точке (`< 6 px`), трактуем это как клик
    /// и ставим/сбрасываем ручной фокус турелей (`SetBaseFocus`).
    pub fn on_pointer_up(&mut self, button: u8) {
        if button == 1 {
            self.camera.end_pan();
        } else if button == 2 {
            self.camera.end_pan();
            if let Some((dx0, dy0)) = self.rmb_down_pos.take() {
                let dx = self.cursor_x - dx0;
                let dy = self.cursor_y - dy0;
                if dx * dx + dy * dy <= 36.0 {
                    self.handle_right_click(self.cursor_x, self.cursor_y);
                }
            }
        }
    }

    /// Колёсико мыши: зум в точку под курсором.
    pub fn on_wheel(&mut self, delta_y: f32, cursor_x: f32, cursor_y: f32) {
        self.camera
            .zoom_at(delta_y, cursor_x, cursor_y, &self.cam_cfg);
    }

    /// Горячие клавиши (`1..5`, `U/R/X` — инструменты, `Space/C` — центровка камеры).
    pub fn on_key(&mut self, code: &str, down: bool) {
        if !down {
            return;
        }
        match code {
            "Digit1" => self.tool = ToolMode::BuildGenerator,
            "Digit2" => self.tool = ToolMode::BuildTurret,
            "Digit3" | "KeyU" => self.tool = ToolMode::Upgrade,
            "Digit4" | "KeyR" => self.tool = ToolMode::Repair,
            "Digit5" | "KeyX" => self.tool = ToolMode::Sell,
            "Space" | "KeyC" => {
                if let Some((x, y)) = self.own_base_pos() {
                    self.camera.x = x;
                    self.camera.y = y;
                }
            }
            _ => {}
        }
    }

    /// Действия из DOM-HUD:
    /// - `action_code == 1`: переключить инструмент на `arg`.
    /// - `action_code == 2`: респавн после `GameOver` (отправляет новый `ClientMsg::Join`).
    pub fn on_hud_action(&mut self, action_code: u8, arg: u32) {
        match action_code {
            1 => {
                if let Some(mode) = ToolMode::from_u8(arg as u8) {
                    self.tool = mode;
                }
            }
            2 if self.is_game_over => self.send_join(),
            _ => {}
        }
    }

    /// Главный шаг кадра (`60 Гц`): периодический `Ping`, интерполяция баз и сборка буферов.
    pub fn tick_frame(&mut self, now_ms: f64, viewport_w: f32, viewport_h: f32) {
        if now_ms.is_finite() {
            self.now_ms = now_ms;
        }
        if viewport_w.is_finite() && viewport_w > 0.0 {
            self.camera.viewport_w = viewport_w;
        }
        if viewport_h.is_finite() && viewport_h > 0.0 {
            self.camera.viewport_h = viewport_h;
        }

        // Раз в `ping_interval_ms` (`2000 мс`) шлём `Ping` для измерения RTT.
        if self.self_player_id.is_some()
            && self.now_ms - self.last_ping_sent_ms >= self.cfg.net.ping_interval_ms
        {
            self.last_ping_sent_ms = self.now_ms;
            self.push_msg(&ClientMsg::Ping {
                client_ms: self.now_ms.max(0.0) as u32,
            });
        }

        self.bufs
            .write_camera(self.camera.x, self.camera.y, self.camera.zoom);

        // Берём интерполированные позиции всех баз и собираем буферы сцены + превью.
        let bases = self
            .snapshots
            .sample_bases(self.now_ms, self.tick_ms, &self.cfg.net);
        let own_predicted = self.predicted_own_buildings();

        let layouts = &self.layouts;
        self.bufs.rebuild_scene(
            &bases,
            self.self_player_id,
            self.self_state.focus_target,
            &own_predicted,
            |pid| {
                layouts
                    .iter()
                    .find(|l| l.player_id == pid)
                    .map(|l| l.buildings.as_slice())
            },
            &self.cfg,
        );
        let dt_extrap_sec = ((self.now_ms - self.last_snap_ms).max(0.0) / 1000.0) as f32;
        self.bufs
            .rebuild_projectiles(&self.last_projectiles, dt_extrap_sec, self.self_player_id);
        self.rebuild_preview(&bases, &own_predicted);
    }

    // --- Указатели и длины плоских буферов в линейной памяти WASM ---

    pub fn camera_ptr(&self) -> *const f32 {
        self.bufs.camera.as_ptr()
    }
    pub fn camera_len(&self) -> usize {
        self.bufs.camera.len()
    }

    pub fn buildings_ptr(&self) -> *const f32 {
        self.bufs.buildings.as_ptr()
    }
    pub fn buildings_len(&self) -> usize {
        self.bufs.buildings.len()
    }

    pub fn preview_ptr(&self) -> *const f32 {
        self.bufs.preview.as_ptr()
    }
    pub fn preview_len(&self) -> usize {
        self.bufs.preview.len()
    }

    pub fn shields_ptr(&self) -> *const f32 {
        self.bufs.shields.as_ptr()
    }
    pub fn shields_len(&self) -> usize {
        self.bufs.shields.len()
    }

    pub fn projectiles_ptr(&self) -> *const f32 {
        self.bufs.projectiles.as_ptr()
    }
    pub fn projectiles_len(&self) -> usize {
        self.bufs.projectiles.len()
    }

    pub fn hp_bars_ptr(&self) -> *const f32 {
        self.bufs.hp_bars.as_ptr()
    }
    pub fn hp_bars_len(&self) -> usize {
        self.bufs.hp_bars.len()
    }

    pub fn focus_marker_ptr(&self) -> *const f32 {
        self.bufs.focus_marker.as_ptr()
    }
    pub fn focus_marker_len(&self) -> usize {
        self.bufs.focus_marker.len()
    }

    // --- Геттеры для DOM-HUD и статичной геометрии арены ---

    pub fn rtt_ms(&self) -> f32 {
        self.rtt_ms
    }
    pub fn energy(&self) -> f32 {
        self.predictor.predicted_energy(self.self_state.energy)
    }
    pub fn energy_cap(&self) -> f32 {
        self.self_state.energy_cap
    }
    pub fn income_per_sec(&self) -> f32 {
        self.self_state.income_per_sec
    }
    pub fn is_overcap(&self) -> bool {
        self.energy() > self.self_state.energy_cap + 1e-3
    }
    pub fn score(&self) -> u32 {
        self.self_state.score
    }
    pub fn shield_sec(&self) -> f32 {
        self.self_player_id
            .map_or(0.0, |pid| self.snapshots.latest_base_shield(pid))
    }
    pub fn is_game_over(&self) -> bool {
        self.is_game_over
    }
    pub fn game_over_score(&self) -> u32 {
        self.game_over_score
    }
    pub fn active_tool(&self) -> u8 {
        self.tool as u8
    }

    pub fn arena_radius(&self) -> f32 {
        self.cfg.arena_radius
    }
    pub fn ring1_radius(&self) -> f32 {
        self.cfg.ring1_radius
    }
    pub fn ring2_radius(&self) -> f32 {
        self.cfg.ring2_radius
    }
    pub fn hex_size(&self) -> f32 {
        self.cfg.hex_size
    }
    pub fn zone_radius(&self) -> f32 {
        self.cfg.core.zone_radius
    }
}

impl Default for ClientApp {
    fn default() -> Self {
        Self::new()
    }
}

impl ClientApp {
    /// Сбрасывает локальное состояние матча и отправляет `ClientMsg::Join`
    /// (используется и при первом подключении WebSocket, и при респавне после `GameOver`).
    fn send_join(&mut self) {
        self.self_player_id = None;
        self.is_game_over = false;
        self.camera_centered = false;
        self.layouts.clear();
        self.last_projectiles.clear();
        self.predictor.clear();
        self.snapshots.clear();
        self.self_state.focus_target = None;

        self.push_msg(&ClientMsg::Join {
            protocol_version: PROTOCOL_VERSION,
            nickname: String::new(),
        });
    }

    fn push_msg(&mut self, msg: &ClientMsg) {
        if let Ok(bytes) = encode_client_msg(msg) {
            self.outgoing.push_back(bytes);
        }
    }

    fn alloc_seq(&mut self) -> u32 {
        let seq = self.next_seq;
        self.next_seq = self.next_seq.wrapping_add(1).max(1);
        seq
    }

    fn own_base_pos(&self) -> Option<(f32, f32)> {
        self.snapshots.latest_base_pos(self.self_player_id?)
    }

    /// Возвращает предсказанный список зданий своей базы (серверные + локальные призраки).
    fn predicted_own_buildings(&self) -> Vec<(Building, bool)> {
        let Some(self_id) = self.self_player_id else {
            return Vec::new();
        };
        let server_buildings = self
            .layouts
            .iter()
            .find(|l| l.player_id == self_id)
            .map_or(&[][..], |l| l.buildings.as_slice());
        self.predictor.predicted_buildings(server_buildings)
    }

    /// Определяет слот своей базы под мировой точкой `(wx, wy)` с учётом активного инструмента.
    ///
    /// Для `BuildGenerator` возвращает слот ромба (даже пустой).
    /// Для `Upgrade / Repair / Sell` ищет уже стоящее здание: сначала в ромбе,
    /// а если там пусто — проверяет `Slot::Full` (чтобы можно было навести на Ядро).
    fn hit_test_own_slot(
        &self,
        wx: f32,
        wy: f32,
        base_x: f32,
        base_y: f32,
        buildings: &[Building],
    ) -> Option<SlotAddr> {
        if self.tool == ToolMode::BuildTurret {
            return world_to_slot(wx, wy, base_x, base_y, self.cfg.hex_size, true);
        }
        let rhomb_addr = world_to_slot(wx, wy, base_x, base_y, self.cfg.hex_size, false)?;
        if self.tool == ToolMode::BuildGenerator {
            return Some(rhomb_addr);
        }
        if buildings.iter().any(|b| b.addr == rhomb_addr) {
            return Some(rhomb_addr);
        }
        let full_addr = SlotAddr::new(rhomb_addr.coord, Slot::Full);
        if buildings.iter().any(|b| b.addr == full_addr) {
            return Some(full_addr);
        }
        None
    }

    /// Обработка короткого ПКМ-клика: ищет вражеское здание под курсором и отправляет
    /// `ClientMsg::SetBaseFocus` (или сбрасывает фокус, если клик пришёлся в пустоту).
    fn handle_right_click(&mut self, sx: f32, sy: f32) {
        let Some(self_id) = self.self_player_id else {
            return;
        };
        let (wx, wy) = self.camera.screen_to_world(sx, sy);

        let mut hit_target: Option<(PlayerId, SlotAddr)> = None;
        for enemy in self.snapshots.latest_bases() {
            if enemy.player_id == self_id {
                continue;
            }
            let Some(layout) = self.layouts.iter().find(|l| l.player_id == enemy.player_id) else {
                continue;
            };
            let Some(rhomb_addr) =
                world_to_slot(wx, wy, enemy.x, enemy.y, self.cfg.hex_size, false)
            else {
                continue;
            };
            if layout.buildings.iter().any(|b| b.addr == rhomb_addr) {
                hit_target = Some((enemy.player_id, rhomb_addr));
                break;
            }
            let full_addr = SlotAddr::new(rhomb_addr.coord, Slot::Full);
            if layout.buildings.iter().any(|b| b.addr == full_addr) {
                hit_target = Some((enemy.player_id, full_addr));
                break;
            }
        }

        self.push_msg(&ClientMsg::SetBaseFocus { target: hit_target });
    }

    /// Обработка ЛКМ: локальная валидация через `stratio-core`, оптимистичный предикт и отправка в сеть.
    fn handle_primary_click(&mut self, sx: f32, sy: f32) {
        let Some((base_x, base_y)) = self.own_base_pos() else {
            return;
        };
        let (wx, wy) = self.camera.screen_to_world(sx, sy);

        let predicted = self.predicted_own_buildings();
        let buildings: Vec<Building> = predicted.iter().map(|(b, _)| *b).collect();
        let energy = self.energy();

        let Some(addr) = self.hit_test_own_slot(wx, wy, base_x, base_y, &buildings) else {
            return;
        };

        match self.tool {
            ToolMode::BuildGenerator | ToolMode::BuildTurret => {
                let kind = if self.tool == ToolMode::BuildTurret {
                    BuildingKind::Turret
                } else {
                    BuildingKind::Generator
                };
                if grid::check_placement(&buildings, kind, addr, &self.cfg).is_err() {
                    return;
                }
                let Some(cost) = economy::build_cost(kind, &self.cfg) else {
                    return;
                };
                let Some(lvl1_hp) = economy::building_max_hp(kind, 1, &self.cfg) else {
                    return;
                };
                if energy < cost {
                    return;
                }

                let seq = self.alloc_seq();
                self.predictor.push(PendingCmd::Build {
                    seq,
                    kind,
                    addr,
                    cost,
                    hp: lvl1_hp,
                });
                self.push_msg(&ClientMsg::Build { seq, kind, addr });
            }
            ToolMode::Upgrade => {
                let Some(b) = buildings.iter().find(|b| b.addr == addr) else {
                    return;
                };
                let Some(cost) = economy::upgrade_cost(b, &self.cfg) else {
                    return;
                };
                let next_level = b.level.saturating_add(1);
                let Some(next_max_hp) = economy::building_max_hp(b.kind, next_level, &self.cfg)
                else {
                    return;
                };
                if energy < cost {
                    return;
                }

                let seq = self.alloc_seq();
                self.predictor.push(PendingCmd::Upgrade {
                    seq,
                    addr,
                    cost,
                    next_level,
                    next_max_hp,
                });
                self.push_msg(&ClientMsg::Upgrade { seq, addr });
            }
            ToolMode::Repair => {
                let Some(b) = buildings.iter().find(|b| b.addr == addr) else {
                    return;
                };
                if !b.repairing && b.hp >= b.max_hp {
                    return;
                }
                let seq = self.alloc_seq();
                self.push_msg(&ClientMsg::Repair { seq, addr });
            }
            ToolMode::Sell => {
                let Some(b) = buildings.iter().find(|b| b.addr == addr) else {
                    return;
                };
                if b.kind == BuildingKind::Core {
                    return;
                }
                let refund = economy::sell_refund(b, &self.cfg);
                let seq = self.alloc_seq();
                self.predictor
                    .push(PendingCmd::Sell { seq, addr, refund });
                self.push_msg(&ClientMsg::Sell { seq, addr });
            }
        }
    }

    /// Вычисляет зелёное/красное превью под курсором и записывает его в `bufs.preview`.
    fn rebuild_preview(
        &mut self,
        bases: &[stratio_protocol::BaseSnap],
        own_predicted: &[(Building, bool)],
    ) {
        self.bufs.clear_preview();
        if !self.has_cursor {
            return;
        }
        let Some(self_id) = self.self_player_id else {
            return;
        };
        let Some(my_base) = bases.iter().find(|b| b.player_id == self_id) else {
            return;
        };

        let (wx, wy) = self.camera.screen_to_world(self.cursor_x, self.cursor_y);
        let buildings: Vec<Building> = own_predicted.iter().map(|(b, _)| *b).collect();
        let energy = self.energy();

        let Some(addr) = self.hit_test_own_slot(wx, wy, my_base.x, my_base.y, &buildings) else {
            return;
        };

        // Прячем превью, когда курсор ушёл далеко за пределы кольца застройки.
        if addr.coord.distance(HexCoord::ORIGIN) > self.cfg.core.build_rings.saturating_add(1) {
            return;
        }

        let (kind, is_valid) = match self.tool {
            ToolMode::BuildGenerator | ToolMode::BuildTurret => {
                let kind = if self.tool == ToolMode::BuildTurret {
                    BuildingKind::Turret
                } else {
                    BuildingKind::Generator
                };
                let geo_ok = grid::check_placement(&buildings, kind, addr, &self.cfg).is_ok();
                let cost_ok = economy::build_cost(kind, &self.cfg).is_some_and(|c| energy >= c);
                (kind, geo_ok && cost_ok)
            }
            ToolMode::Upgrade => {
                let Some(b) = buildings.iter().find(|b| b.addr == addr) else {
                    return;
                };
                let ok = economy::upgrade_cost(b, &self.cfg).is_some_and(|c| energy >= c);
                (b.kind, ok)
            }
            ToolMode::Repair => {
                let Some(b) = buildings.iter().find(|b| b.addr == addr) else {
                    return;
                };
                (b.kind, b.repairing || b.hp < b.max_hp)
            }
            ToolMode::Sell => {
                let Some(b) = buildings.iter().find(|b| b.addr == addr) else {
                    return;
                };
                (b.kind, b.kind != BuildingKind::Core)
            }
        };

        self.bufs.write_preview(
            my_base.x,
            my_base.y,
            addr,
            kind,
            is_valid,
            self.cfg.hex_size,
        );
    }
}
