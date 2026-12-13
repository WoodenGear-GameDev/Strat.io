//! Загрузка централизованного баланса Stratio из `balance/*.toml`.
//! Опирается на docs/architecture.md §3: `BalanceConfig::embedded()` вшивает TOML-файлы
//! при компиляции через `include_str!`, поэтому одинаковые числа работают и на сервере,
//! и в браузерном WASM без доступа к файловой системе.

use serde::Deserialize;

use crate::building::BuildingKind;
use crate::drone::DroneKind;

/// Единый контейнер параметров баланса, передаваемый в функции ядра по ссылке `&BalanceConfig`.
pub struct BalanceConfig {
    /// Параметры мира и геометрии арены из `balance/world.toml`.
    pub world: WorldConfig,
    /// Характеристики 6 видов модулей × 3 уровня из `balance/buildings.toml`.
    pub buildings: BuildingsConfig,
    /// Параметры экономики (старт, продажа, ремонт) из `balance/economy.toml`.
    pub economy: EconomyConfig,
    /// Параметры 3 типов дронов и правила руления/колец из `balance/drones.toml`.
    pub drones: DronesConfig,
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
    /// Жёсткий лимит игроков в одной комнате.
    pub max_players: usize,
    /// Количество предвычисленных якорных точек спирали подсолнуха в Кольце 1 (`64–128`).
    pub spawn_points_count: usize,
    /// Минимальный радиус спавна баз от центра арены `(0, 0)`.
    pub spawn_min_radius: f32,
    /// Максимальный радиус спавна баз внутри Кольца 1.
    pub spawn_max_radius: f32,
}

/// Все параметры зданий из `balance/buildings.toml`.
#[derive(Deserialize)]
pub struct BuildingsConfig {
    /// Радиус открываемых гексов вокруг живого Узла (`balance.json: node_hex_radius`).
    pub node_hex_radius: i32,
    /// Множитель цены в Эссенции (`1.45^N`) при постройке Lv1 Узла.
    pub node_cost_mult: f32,
    /// Множитель цены в Эссенции (`1.45^N`) при постройке Lv1 Движка.
    pub engine_cost_mult: f32,
    /// Сколько секунд руина уничтоженного врагом модуля блокирует слот и разрывает связность базы.
    pub ruin_sec: f32,
    pub hq: BuildingSpec,
    pub generator: BuildingSpec,
    pub turret: BuildingSpec,
    pub barracks: BuildingSpec,
    pub node: BuildingSpec,
    pub engine: BuildingSpec,
}

/// Характеристики одного вида здания на 3 уровнях (Lv1, Lv2, Lv3).
/// Фиксированный массив `[BuildingLevelConfig; 3]` заставляет `serde` проверить при старте,
/// что в TOML заданы ровно 3 уровня.
#[derive(Deserialize)]
pub struct BuildingSpec {
    pub levels: [BuildingLevelConfig; 3],
}

/// Характеристики одного уровня здания.
/// `#[serde(default)]` подставляет `0.0`, если поле опущено в TOML (например `energy_cap` у Турели).
#[derive(Deserialize)]
pub struct BuildingLevelConfig {
    /// Стоимость постройки Lv1 или апгрейда на этот уровень в Энергии.
    pub cost: f32,
    /// Стоимость постройки Lv1 или апгрейда на этот уровень в Эссенции.
    #[serde(default)]
    pub essence_cost: f32,
    /// Максимальный запас здоровья (HP) на этом уровне.
    pub hp: f32,
    /// Вклад модуля в базовый лимит Энергии `energy_cap`.
    #[serde(default)]
    pub energy_cap: f32,
    /// Пассивная генерация Энергии в секунду.
    #[serde(default)]
    pub income_per_sec: f32,
    /// Базовый интервал спавна дрона в секундах (используется у Казармы).
    #[serde(default)]
    pub spawn_interval_sec: f32,
    /// Локальный лимит снабжения одной Казармы (`3 / 4 / 6` по уровням).
    #[serde(default)]
    pub supply_cap: u8,
}

/// Параметры экономики из `balance/economy.toml`.
#[derive(Deserialize)]
pub struct EconomyConfig {
    pub starting_energy: f32,
    pub sell_refund_ratio: f32,
    pub essence_sell_refund_ratio: f32,
    pub repair_energy_per_hp: f32,
    pub repair_full_duration_sec: f32,
    pub repair_min_duration_sec: f32,
}

/// Параметры дронов и полярного руления из `balance/drones.toml`.
#[derive(Deserialize)]
pub struct DronesConfig {
    pub cross_ring_speed_step: f32,
    pub cross_ring_speed_floor: f32,
    pub cross_ring_dps_per_tier: f32,
    pub unit_vision_radius: f32,
    pub manual_arrive_radius: f32,
    pub dock_extra_hexes: f32,
    pub raider: DroneSpec,
    pub shooter: DroneSpec,
    pub titan: DroneSpec,
}

/// Характеристики одного типа дрона (Рейдер / Стрелок / Титан).
#[derive(Deserialize)]
pub struct DroneSpec {
    pub cost: f32,
    pub radius: f32,
    pub hp: f32,
    pub speed: f32,
    pub supply_cost: u8,
    pub spawn_interval_mult: f32,
    pub min_barracks_level: u8,
}

impl DronesConfig {
    /// Возвращает характеристики дрона вида `kind`.
    pub fn spec(&self, kind: DroneKind) -> &DroneSpec {
        match kind {
            DroneKind::Raider => &self.raider,
            DroneKind::Shooter => &self.shooter,
            DroneKind::Titan => &self.titan,
        }
    }
}

impl BuildingsConfig {
    /// Возвращает характеристики модуля `kind` на уровне `level` (`1..=3`).
    pub fn level(&self, kind: BuildingKind, level: u8) -> &BuildingLevelConfig {
        let spec = match kind {
            BuildingKind::Hq => &self.hq,
            BuildingKind::Generator => &self.generator,
            BuildingKind::Turret => &self.turret,
            BuildingKind::Barracks => &self.barracks,
            BuildingKind::Node => &self.node,
            BuildingKind::Engine => &self.engine,
        };
        let index = (level.clamp(1, 3) - 1) as usize;
        &spec.levels[index]
    }
}

impl BalanceConfig {
    /// Собирает конфиг баланса из вшитых на этапе компиляции файлов `balance/*.toml`.
    pub fn embedded() -> Self {
        let world_toml = include_str!("../../../../balance/world.toml");
        let buildings_toml = include_str!("../../../../balance/buildings.toml");
        let economy_toml = include_str!("../../../../balance/economy.toml");
        let drones_toml = include_str!("../../../../balance/drones.toml");

        let world: WorldConfig =
            toml::from_str(world_toml).expect("balance/world.toml должен быть валидным TOML");
        let buildings: BuildingsConfig = toml::from_str(buildings_toml)
            .expect("balance/buildings.toml должен быть валидным TOML");
        let economy: EconomyConfig =
            toml::from_str(economy_toml).expect("balance/economy.toml должен быть валидным TOML");
        let drones: DronesConfig =
            toml::from_str(drones_toml).expect("balance/drones.toml должен быть валидным TOML");

        Self {
            world,
            buildings,
            economy,
            drones,
        }
    }
}
