mod config;

use std::collections::VecDeque;

use config::CameraConfig;
use stratio_protocol::{
    BalanceConfig, ClientMsg, DotSnap, PROTOCOL_VERSION, PlayerId, ServerMsg, decode_server_msg,
    encode_client_msg,
};
use wasm_bindgen::prelude::wasm_bindgen;

// Автоматически вызывается при загрузке `.wasm` в браузере.
// В dev-сборке перенаправляет Rust-паники в читаемый стектрейс в DevTools;
// в release-сборке код внутри `#[cfg(debug_assertions)]` полностью вырезается.
#[wasm_bindgen(start)]
pub fn wasm_start() {
    #[cfg(debug_assertions)]
    console_error_panic_hook::set_once();
}

// Один принятый снапшот вместе с локальной меткой времени браузера (`performance.now()`).
struct TimedSnapshot {
    recv_ms: f64,
    dots: Vec<DotSnap>,
}

// Камера локального игрока: хранит мировую точку в центре его экрана и масштаб.
struct Camera {
    x: f32,
    y: f32,
    zoom: f32,
    viewport_w: f32,
    viewport_h: f32,
    is_panning: bool,
    last_pointer_x: f32,
    last_pointer_y: f32,
}

impl Camera {
    fn new(cam_cfg: &CameraConfig) -> Self {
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

    // Перевод экранных координат курсора (левый верхний угол = 0,0) в мировые координаты арены.
    fn screen_to_world(&self, sx: f32, sy: f32) -> (f32, f32) {
        let wx = self.x + (sx - self.viewport_w * 0.5) / self.zoom;
        let wy = self.y + (sy - self.viewport_h * 0.5) / self.zoom;
        (wx, wy)
    }

    // Зум колёсиком «в точку под курсором»: мировая точка под мышкой остаётся на месте.
    fn zoom_at(&mut self, delta_y: f32, cursor_x: f32, cursor_y: f32, cam_cfg: &CameraConfig) {
        if !delta_y.is_finite() || !cursor_x.is_finite() || !cursor_y.is_finite() {
            return;
        }
        let (before_x, before_y) = self.screen_to_world(cursor_x, cursor_y);
        // Плавный экспоненциальный зум: одинаково комфортный и для мыши, и для тачпада.
        let factor = (-delta_y * cam_cfg.wheel_zoom_sensitivity).exp();
        self.zoom = (self.zoom * factor).clamp(cam_cfg.min_zoom, cam_cfg.max_zoom);
        let (after_x, after_y) = self.screen_to_world(cursor_x, cursor_y);
        self.x += before_x - after_x;
        self.y += before_y - after_y;
    }
}

// Главное клиентское ядро в WebAssembly.
// TypeScript только пробрасывает сюда байты WebSocket и события мыши,
// а на каждом кадре читает готовые плоские буферы `Float32Array` для PixiJS.
#[wasm_bindgen]
pub struct ClientApp {
    cfg: BalanceConfig,
    cam_cfg: CameraConfig,
    self_player_id: Option<PlayerId>,
    tick_ms: f64,
    next_seq: u32,
    // Очередь исходящих бинарных пакетов (`postcard`), которые TS забирает и шлёт в WebSocket.
    outgoing: VecDeque<Vec<u8>>,
    // Кольцевая история снапшотов для плавной интерполяции при пинге и джиттере.
    snapshots: VecDeque<TimedSnapshot>,
    last_snap_recv_ms: Option<f64>,
    jitter_ms: f64,
    // Состояние измерения RTT (Ping/Pong).
    last_ping_sent_ms: f64,
    rtt_ms: f32,
    // Текущее время кадра (обновляется в `tick_frame`).
    now_ms: f64,
    // Камера и флаг однократной центровки на собственной точке при первом спавне.
    camera: Camera,
    camera_centered: bool,
    // Плоский буфер камеры: `[cam_x, cam_y, zoom]` (stride = 3).
    camera_buf: [f32; 3],
    // Плоский буфер точек: `[x, y, is_self]` на каждую точку (stride = 3).
    dots_buf: Vec<f32>,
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
            outgoing: VecDeque::new(),
            snapshots: VecDeque::with_capacity(cfg.net.max_snapshot_history),
            last_snap_recv_ms: None,
            jitter_ms: 0.0,
            last_ping_sent_ms: -cfg.net.ping_interval_ms,
            rtt_ms: 0.0,
            now_ms: 0.0,
            camera: Camera::new(&cam_cfg),
            camera_centered: false,
            camera_buf: [0.0, 0.0, cam_cfg.default_zoom],
            dots_buf: Vec::new(),
        }
    }

    // Вызывается из `net.ts` при открытии WebSocket: ставит в очередь `ClientMsg::Join`.
    pub fn on_ws_open(&mut self) {
        self.self_player_id = None;
        self.camera_centered = false;
        self.snapshots.clear();
        self.last_snap_recv_ms = None;
        self.jitter_ms = 0.0;

        self.push_msg(&ClientMsg::Join {
            protocol_version: PROTOCOL_VERSION,
            nickname: String::new(),
        });
    }

    // Принимает сырой бинарный фрейм от сервера, декодирует `postcard` и обновляет состояние.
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
                self.tick_ms = 1000.0 / f64::from(tick_rate_hz.max(1));
            }
            ServerMsg::Snapshot { dots, .. } => {
                // Оцениваем джиттер сети как сглаженное отклонение интервала между пакетами от `tick_ms`.
                if let Some(prev_ms) = self.last_snap_recv_ms {
                    let delta = (self.now_ms - prev_ms).max(0.0);
                    let dev = (delta - self.tick_ms).abs();
                    let alpha = self.cfg.net.jitter_ema_alpha;
                    self.jitter_ms = self.jitter_ms * (1.0 - alpha) + dev * alpha;
                }
                self.last_snap_recv_ms = Some(self.now_ms);

                // При первом появлении нашей точки центрируем камеру на ней.
                if !self.camera_centered
                    && let Some(self_id) = self.self_player_id
                    && let Some(my_dot) = dots.iter().find(|d| d.player_id == self_id)
                {
                    self.camera.x = my_dot.x;
                    self.camera.y = my_dot.y;
                    self.camera_centered = true;
                }

                if self.snapshots.len() >= self.cfg.net.max_snapshot_history {
                    self.snapshots.pop_front();
                }
                self.snapshots.push_back(TimedSnapshot {
                    recv_ms: self.now_ms,
                    dots,
                });
            }
            ServerMsg::Pong { client_ms } => {
                // Вычисляем RTT с учётом возможного переполнения `u32` (wrapping_sub).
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

    // Отдаёт следующий исходящий пакет для отправки в WebSocket (`undefined`, если очередь пуста).
    pub fn take_outgoing_bytes(&mut self) -> Option<Vec<u8>> {
        self.outgoing.pop_front()
    }

    // Обработка нажатия кнопки мыши:
    // - ЛКМ (0): отправляем команду движения точки `MoveDot` в мировые координаты клика;
    // - СКМ (1) или ПКМ (2): начинаем перетаскивание камеры (панорамирование).
    pub fn on_pointer_down(&mut self, x: f32, y: f32, button: u8) {
        if !x.is_finite() || !y.is_finite() {
            return;
        }
        match button {
            0 => {
                if self.self_player_id.is_none() {
                    return;
                }
                let (target_x, target_y) = self.camera.screen_to_world(x, y);
                let seq = self.next_seq;
                self.next_seq = self.next_seq.wrapping_add(1).max(1);
                self.push_msg(&ClientMsg::MoveDot {
                    seq,
                    target_x,
                    target_y,
                });
            }
            1 | 2 => {
                self.camera.is_panning = true;
                self.camera.last_pointer_x = x;
                self.camera.last_pointer_y = y;
            }
            _ => {}
        }
    }

    // Перемещение курсора: если зажата кнопка панорамирования — двигаем камеру.
    pub fn on_pointer_move(&mut self, x: f32, y: f32) {
        if !self.camera.is_panning || !x.is_finite() || !y.is_finite() {
            return;
        }
        let dx = x - self.camera.last_pointer_x;
        let dy = y - self.camera.last_pointer_y;
        self.camera.last_pointer_x = x;
        self.camera.last_pointer_y = y;
        self.camera.x -= dx / self.camera.zoom;
        self.camera.y -= dy / self.camera.zoom;
    }

    // Отпускание кнопки мыши: завершаем панорамирование.
    pub fn on_pointer_up(&mut self, button: u8) {
        if button == 1 || button == 2 {
            self.camera.is_panning = false;
        }
    }

    // Колёсико мыши: масштабируем камеру относительно позиции курсора.
    pub fn on_wheel(&mut self, delta_y: f32, cursor_x: f32, cursor_y: f32) {
        self.camera
            .zoom_at(delta_y, cursor_x, cursor_y, &self.cam_cfg);
    }

    // Главный шаг кадра (вызывается из `requestAnimationFrame` на 60 Гц):
    // 1) раз в 2 секунды ставит `Ping` в очередь;
    // 2) интерполирует позиции всех точек между двумя ближайшими снапшотами;
    // 3) заполняет плоские буферы `camera_buf` и `dots_buf` для PixiJS.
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

        // Периодический Ping для замера RTT по интервалу из `cfg.net`.
        if self.self_player_id.is_some()
            && self.now_ms - self.last_ping_sent_ms >= self.cfg.net.ping_interval_ms
        {
            self.last_ping_sent_ms = self.now_ms;
            self.push_msg(&ClientMsg::Ping {
                client_ms: self.now_ms.max(0.0) as u32,
            });
        }

        // Обновляем буфер камеры: [cam_x, cam_y, zoom].
        self.camera_buf[0] = self.camera.x;
        self.camera_buf[1] = self.camera.y;
        self.camera_buf[2] = self.camera.zoom;

        // Адаптивная задержка интерполяции по параметрам из `cfg.net`.
        let net = &self.cfg.net;
        let interp_delay_ms = (self.tick_ms * net.interp_base_ticks
            + self.jitter_ms * net.interp_jitter_mult)
            .clamp(
                self.tick_ms * net.interp_min_ticks,
                self.tick_ms * net.interp_max_ticks,
            );
        let render_time = self.now_ms - interp_delay_ms;

        self.rebuild_dots_buf(render_time);
    }

    // Указатель и длина буфера камеры `[cam_x, cam_y, zoom]` в линейной памяти WASM.
    pub fn camera_ptr(&self) -> *const f32 {
        self.camera_buf.as_ptr()
    }

    pub fn camera_len(&self) -> usize {
        self.camera_buf.len()
    }

    // Указатель и длина буфера точек `[x, y, is_self, ...]` в линейной памяти WASM.
    pub fn dots_ptr(&self) -> *const f32 {
        self.dots_buf.as_ptr()
    }

    pub fn dots_len(&self) -> usize {
        self.dots_buf.len()
    }

    // Сглаженный RTT в миллисекундах для HUD.
    pub fn rtt_ms(&self) -> f32 {
        self.rtt_ms
    }

    // Геометрия арены из `BalanceConfig`, чтобы TS-рендер не хардкодил числа баланса.
    pub fn arena_radius(&self) -> f32 {
        self.cfg.arena_radius
    }

    pub fn ring1_radius(&self) -> f32 {
        self.cfg.ring1_radius
    }

    pub fn ring2_radius(&self) -> f32 {
        self.cfg.ring2_radius
    }

    pub fn dot_radius(&self) -> f32 {
        self.cfg.dot_radius
    }
}

impl Default for ClientApp {
    fn default() -> Self {
        Self::new()
    }
}

impl ClientApp {
    // Кодирует сообщение в `postcard` и кладёт в исходящую очередь.
    fn push_msg(&mut self, msg: &ClientMsg) {
        if let Ok(bytes) = encode_client_msg(msg) {
            self.outgoing.push_back(bytes);
        }
    }

    // Заполняет плоский буфер `dots_buf` с линейной интерполяцией между парой снапшотов.
    fn rebuild_dots_buf(&mut self, render_time: f64) {
        self.dots_buf.clear();

        let Some(newest) = self.snapshots.back() else {
            return;
        };

        // Если история из 1 снапшота или `render_time` уже догнал самый свежий — рисуем последний.
        if self.snapshots.len() < 2 || render_time >= newest.recv_ms {
            for dot in &newest.dots {
                push_dot(&mut self.dots_buf, self.self_player_id, dot.player_id, dot.x, dot.y);
            }
            return;
        }

        // Ищем пару соседних снапшотов `(prev, next)`, между которыми лежит `render_time`.
        let mut pair: Option<(&TimedSnapshot, &TimedSnapshot)> = None;
        for i in 0..(self.snapshots.len() - 1) {
            if let (Some(a), Some(b)) = (self.snapshots.get(i), self.snapshots.get(i + 1))
                && a.recv_ms <= render_time
                && render_time <= b.recv_ms
            {
                pair = Some((a, b));
                break;
            }
        }

        // Если `render_time` оказался старее самого первого снапшота — берём самый первый.
        let Some((prev, next)) = pair else {
            if let Some(oldest) = self.snapshots.front() {
                for dot in &oldest.dots {
                    push_dot(&mut self.dots_buf, self.self_player_id, dot.player_id, dot.x, dot.y);
                }
            }
            return;
        };

        let span = (next.recv_ms - prev.recv_ms).max(1.0);
        let t = ((render_time - prev.recv_ms) / span).clamp(0.0, 1.0) as f32;

        // Для каждой точки в `next` ищем её позицию в `prev` и интерполируем `prev -> next`.
        for dot_next in &next.dots {
            let (x, y) = match prev.dots.iter().find(|d| d.player_id == dot_next.player_id) {
                Some(dot_prev) => (
                    dot_prev.x + (dot_next.x - dot_prev.x) * t,
                    dot_prev.y + (dot_next.y - dot_prev.y) * t,
                ),
                // Новая точка, которой ещё не было в `prev`, появляется сразу в позиции `next`.
                None => (dot_next.x, dot_next.y),
            };
            push_dot(&mut self.dots_buf, self.self_player_id, dot_next.player_id, x, y);
        }
    }
}

// Свободная функция вместо `&mut self`-метода: так borrow checker видит,
// что мы одновременно читаем `self.snapshots` и пишем в отдельное поле `self.dots_buf`.
fn push_dot(
    buf: &mut Vec<f32>,
    self_player_id: Option<PlayerId>,
    player_id: PlayerId,
    x: f32,
    y: f32,
) {
    let is_self = if self_player_id == Some(player_id) {
        1.0
    } else {
        0.0
    };
    buf.push(x);
    buf.push(y);
    buf.push(is_self);
}
