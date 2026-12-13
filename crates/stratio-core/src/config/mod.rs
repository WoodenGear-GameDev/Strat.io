//! Загрузка централизованного баланса Stratio из `balance/*.toml`.
//! Опирается на docs/architecture.md §3: `BalanceConfig::embedded()` вшивает TOML-файлы
//! при компиляции через `include_str!`, поэтому одинаковые числа работают и на сервере,
//! и в браузерном WASM без доступа к файловой системе.

use serde::Deserialize;

/// Единый контейнер параметров баланса, передаваемый в функции ядра по ссылке `&BalanceConfig`.
pub struct BalanceConfig {
    /// Параметры мира и геометрии арены из `balance/world.toml`.
    pub world: WorldConfig,
}

/// Поля из `balance/world.toml`, реально используемые в текущем коде (Just-In-Time).
/// Атрибут `#[derive(Deserialize)]` автоматически генерирует код чтения полей из TOML.
#[derive(Deserialize)]
pub struct WorldConfig {
    /// Радиус описанной окружности одного гекса в мировых пикселях (`balance.json: hex_size`).
    pub hex_size: f32,
    /// Внешняя граница Кольца 1 (зона спавна и баз Lv1; `balance.json: ring1_radius`).
    pub ring1_radius: f32,
    /// Внешняя граница Кольца 2 (зона баз Lv2; `balance.json: ring2_radius`).
    pub ring2_radius: f32,
    /// Внешняя граница Кольца 3 и всей круглой арены (`balance.json: map_radius`).
    pub map_radius: f32,
    /// Физический радиус диска зоны Ядра Lv1 в мировых пикселях (`balance.json: zone_base_radius`).
    pub zone_base_radius: f32,
    /// Дополнительный радиус обзора базы сверх диска зоны (`balance.json: base_vision_extra`).
    pub base_vision_extra: f32,
    /// Скорость пана камеры с клавиатуры (`WASD` / Стрелки) в пикселях/сек (`balance.json: camera_wasd_speed`).
    pub camera_wasd_speed: f32,
}

impl BalanceConfig {
    /// Собирает конфиг баланса из вшитых на этапе компиляции файлов `balance/*.toml`.
    ///
    /// Если в `balance/world.toml` допущена синтаксическая ошибка или неверный тип поля,
    /// парсинг завершится паникой с понятным сообщением (`.expect(...)`), чтобы сломанный
    /// баланс обнаруживался немедленно при запуске.
    pub fn embedded() -> Self {
        // `include_str!` читает файл с диска во время компиляции и встраивает его текст
        // прямо в бинарник как строку `&'static str`. Это работает даже в браузерном WASM.
        let world_toml = include_str!("../../../../balance/world.toml");

        // `toml::from_str` через `serde` разбирает текст TOML и заполняет `WorldConfig`.
        // Возвращается `Result<WorldConfig, Error>`: `.expect(...)` достаёт готовое значение
        // из `Ok(...)` или останавливает программу с текстом ошибки при `Err(...)`.
        let world: WorldConfig =
            toml::from_str(world_toml).expect("balance/world.toml должен быть валидным TOML");

        // Возвращаем собранный `BalanceConfig` (в Rust последняя строка без `;` — это return).
        Self { world }
    }
}
