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

// Параметры одного уровня Ядра (в Этапе 1 используется только Ур. 1;
// в Этапе 2 эта же структура ляжет в массив уровней Ядра 1..3).
#[derive(Debug, Clone, Copy)]
pub struct CoreLevelConfig {
    /// Максимальный запас здоровья Ядра Ур. 1.
    pub hp: f32,
    /// Базовая ёмкость хранилища Энергии, которую даёт Ядро.
    pub energy_cap: f32,
    /// Пассивный доход Энергии от Ядра (единиц в секунду).
    pub income_per_sec: f32,
    /// Доступное кольцо застройки вокруг Ядра в гексах (`1` = 6 соседних гексов).
    pub build_rings: u8,
    /// Визуальный радиус зоны застройки и стартового щита (в мировых единицах).
    pub zone_radius: f32,
}

// Параметры одного уровня Генератора (Ур. 1 или Ур. 2).
#[derive(Debug, Clone, Copy)]
pub struct GeneratorLevelConfig {
    /// Цена постройки (для Ур. 1) или апгрейда (для Ур. 2) в Энергии.
    pub cost: f32,
    /// Прибавка к лимиту Энергии игрока.
    pub energy_cap: f32,
    /// Максимальное здоровье Генератора на этом уровне.
    pub hp: f32,
    /// Пассивный доход Энергии (единиц в секунду).
    pub income_per_sec: f32,
}

// Параметры одного уровня Турели в режиме Автопушки (Ур. 1 или Ур. 2).
#[derive(Debug, Clone, Copy)]
pub struct TurretLevelConfig {
    /// Цена постройки (для Ур. 1) или апгрейда (для Ур. 2) в Энергии.
    pub cost: f32,
    /// Максимальное здоровье Турели на этом уровне.
    pub hp: f32,
    /// Скорострельность (выстрелов в секунду).
    pub fire_rate: f32,
    /// Базовый урон одного снаряда.
    pub damage: f32,
    /// Дальность стрельбы от центра турели (в мировых единицах).
    pub range: f32,
    /// Скорость полёта снаряда (в мировых единицах в секунду).
    pub projectile_speed: f32,
    /// Расход Энергии на один выстрел (если не хватает — турель ждёт).
    pub shot_cost: f32,
}

// Корневой конфиг баланса и сетевого протокола (общий для сервера и клиента).
#[derive(Debug, Clone, Copy)]
pub struct BalanceConfig {
    pub arena_radius: f32,
    pub ring1_radius: f32,
    pub ring2_radius: f32,
    pub spawn_max_radius: f32,
    pub tick_rate_hz: u16,
    /// Длина стороны flat-top гекса (`a` в спецификации).
    pub hex_size: f32,
    /// Стартовый запас Энергии при спавне базы.
    pub starting_energy: f32,
    /// Длительность стартового щита неуязвимости Ядра (в секундах).
    pub spawn_protection_sec: f32,
    /// Доля стоимости, возвращаемая при продаже целого (100% HP) здания.
    pub sell_refund_ratio: f32,
    /// Расход Энергии на восстановление 1 единицы HP при ремонте.
    pub repair_energy_per_hp: f32,
    /// Время полного ремонта здания с 0% до 100% HP (в секундах).
    pub repair_full_duration_sec: f32,
    /// Множитель урона турелей по зданиям (ускоряет осаду вражеских баз).
    pub turret_building_dmg_mult: f32,
    /// Доля вложенной стоимости здания, выдаваемая убийце Энергией за его уничтожение.
    pub building_kill_energy_ratio: f32,
    /// Награда Энергией убийце за уничтожение вражеского Ядра.
    pub hq_kill_energy_reward: f32,
    /// Награда очками убийце за уничтожение вражеского Ядра.
    pub hq_kill_score: u32,
    pub core: CoreLevelConfig,
    /// Параметры Генератора для Ур. 1 (`[0]`) и Ур. 2 (`[1]`).
    pub generator_levels: [GeneratorLevelConfig; 2],
    /// Параметры Турели (Автопушки) для Ур. 1 (`[0]`) и Ур. 2 (`[1]`).
    pub turret_levels: [TurretLevelConfig; 2],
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
            hex_size: 34.0,
            starting_energy: 140.0,
            spawn_protection_sec: 40.0,
            sell_refund_ratio: 0.75,
            repair_energy_per_hp: 0.35,
            repair_full_duration_sec: 10.0,
            turret_building_dmg_mult: 1.30,
            building_kill_energy_ratio: 0.60,
            hq_kill_energy_reward: 140.0,
            hq_kill_score: 400,
            core: CoreLevelConfig {
                hp: 1400.0,
                energy_cap: 400.0,
                income_per_sec: 3.0,
                build_rings: 1,
                zone_radius: 95.0,
            },
            generator_levels: [
                GeneratorLevelConfig {
                    cost: 20.0,
                    energy_cap: 50.0,
                    hp: 120.0,
                    income_per_sec: 1.8,
                },
                GeneratorLevelConfig {
                    cost: 45.0,
                    energy_cap: 90.0,
                    hp: 200.0,
                    income_per_sec: 3.1,
                },
            ],
            turret_levels: [
                TurretLevelConfig {
                    cost: 70.0,
                    hp: 300.0,
                    fire_rate: 2.5,
                    damage: 8.0,
                    range: 280.0,
                    projectile_speed: 780.0,
                    shot_cost: 0.5,
                },
                TurretLevelConfig {
                    cost: 160.0,
                    hp: 520.0,
                    fire_rate: 2.7,
                    damage: 13.0,
                    range: 300.0,
                    projectile_speed: 820.0,
                    shot_cost: 1.0,
                },
            ],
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

    /// Удобный доступ к параметрам Генератора по 1-based уровню (`1` или `2`).
    pub const fn generator_level(&self, level: u8) -> Option<&GeneratorLevelConfig> {
        match level {
            1 => Some(&self.generator_levels[0]),
            2 => Some(&self.generator_levels[1]),
            _ => None,
        }
    }

    /// Удобный доступ к параметрам Турели по 1-based уровню (`1` или `2`).
    pub const fn turret_level(&self, level: u8) -> Option<&TurretLevelConfig> {
        match level {
            1 => Some(&self.turret_levels[0]),
            2 => Some(&self.turret_levels[1]),
            _ => None,
        }
    }
}

impl Default for BalanceConfig {
    fn default() -> Self {
        Self::default_config()
    }
}
