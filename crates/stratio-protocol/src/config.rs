// Единый источник общих параметров игры и сети (`stratio-protocol`).
// Используется и сервером (`stratio-game`), и клиентом (`stratio-wasm`),
// поэтому они гарантированно работают с одинаковыми значениями без передачи конфига по сети.

// Сетевые лимиты сервера и параметры сглаживания/интерполяции клиента.
#[derive(Debug, Clone, Copy)]
pub struct NetConfig {
    // Максимальный размер одного входящего WebSocket-фрейма (байт).
    pub max_ws_frame_bytes: usize,
    // Максимум команд от одного игрока за один тик сервера (защита от флуда).
    pub max_cmds_per_tick: u8,
    // Период отправки Ping для измерения RTT (мс).
    pub ping_interval_ms: f64,
    // Сколько последних снапшотов клиент хранит для интерполяции.
    pub max_snapshot_history: usize,
    // Базовая, минимальная и максимальная задержка интерполяции (в тиках сервера).
    pub interp_base_ticks: f64,
    pub interp_min_ticks: f64,
    pub interp_max_ticks: f64,
    // Множитель джиттера сети, добавляемый к задержке интерполяции.
    pub interp_jitter_mult: f64,
    // Коэффициенты экспоненциального сглаживания (EMA) для джиттера и RTT.
    pub jitter_ema_alpha: f64,
    pub rtt_ema_alpha: f32,
}

// Корневой конфиг баланса и сетевого протокола (общий для сервера и клиента).
#[derive(Debug, Clone, Copy)]
pub struct BalanceConfig {
    pub arena_radius: f32,
    pub ring1_radius: f32,
    pub ring2_radius: f32,
    pub spawn_max_radius: f32,
    pub tick_rate_hz: u16,
    // Временные параметры точки для Шага 1.1 (удалятся в Шаге 1.2).
    pub dot_speed: f32,
    pub dot_radius: f32,
    pub net: NetConfig,
}

impl BalanceConfig {
    pub const fn default_config() -> Self {
        Self {
            arena_radius: 4500.0,
            ring1_radius: 2050.0,
            ring2_radius: 3300.0,
            spawn_max_radius: 1350.0,
            tick_rate_hz: 20,
            dot_speed: 320.0,
            dot_radius: 20.0,
            net: NetConfig {
                max_ws_frame_bytes: 4 * 1024,
                max_cmds_per_tick: 16,
                ping_interval_ms: 2000.0,
                max_snapshot_history: 8,
                interp_base_ticks: 1.75,
                interp_min_ticks: 1.5,
                interp_max_ticks: 4.0,
                interp_jitter_mult: 1.5,
                jitter_ema_alpha: 0.15,
                rtt_ema_alpha: 0.2,
            },
        }
    }
}

impl Default for BalanceConfig {
    fn default() -> Self {
        Self::default_config()
    }
}
