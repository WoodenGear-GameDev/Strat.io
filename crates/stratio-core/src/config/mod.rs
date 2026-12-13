//! Загрузка централизованного баланса Stratio из `balance/*.toml`.
//! Опирается на docs/architecture.md §3: `BalanceConfig::embedded()` вшивает TOML-файлы
//! при компиляции через `include_str!`, поэтому одинаковые числа работают и на сервере,
//! и в браузерном WASM без доступа к файловой системе.

use serde::Deserialize;

use crate::building::{BuildingKind, TurretMode};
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
    /// Боевые параметры (3 режима Турели, ближний бой, награды, красный туман) из `balance/combat.toml`.
    pub combat: CombatConfig,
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
    pub spawn_protection_sec: f32,
    pub hq_upgrade_shield_sec: f32,
    pub shield_push_extra_radius: f32,
    pub shield_push_impulse: f32,
    pub shield_reflect_mult: f32,
    pub zone_lv2_radius: f32,
    pub ring_margin: f32,
    pub gravity_pull_strength: f32,
    pub max_base_speed: f32,
    pub zone_repulsion_strength: f32,
    pub teleport_zone_clearance: f32,
    pub teleport_node_clearance: f32,
    pub teleport_base_cost: f32,
    pub teleport_module_cost: f32,
    pub teleport_dist_factor: f32,
    pub teleport_ring_penalty: f32,
    pub teleport_charge_sec: f32,
    pub teleport_patrol_pull_speed: f32,
    pub node_vision_extra: f32,
    pub turret_vision_per_turret: f32,
    pub turret_vision_cap: f32,
    pub server_fog_pad: f32,
    pub minimap_leader_min_score: f32,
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
    pub radius: f32,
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
    /// Масса модуля (участвует в скорости базы на Движках).
    #[serde(default)]
    pub mass: f32,
    /// Тяга Движка (суммируется по всем Движкам базы).
    #[serde(default)]
    pub thrust: f32,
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
    pub garrison_alarm_sec: f32,
    pub garrison_alarm_extra_radius: f32,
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
    pub damage: f32,
    pub attack_cooldown_sec: f32,
    pub speed: f32,
    pub range: f32,
    pub aggro_range: f32,
    pub supply_cost: u8,
    pub spawn_interval_mult: f32,
    pub min_barracks_level: u8,
    pub recoil_unit: f32,
    pub bounce_building: f32,
    pub coll_bounce_building: f32,
}

/// Боевые параметры из `balance/combat.toml`.
#[derive(Deserialize)]
pub struct CombatConfig {
    pub raider_fortified_dmg_mult: f32,
    pub raider_generator_dmg_mult: f32,
    pub titan_self_recoil_mult: f32,
    pub titan_vs_enemy_recoil_mult: f32,
    pub urgent_defense_range: f32,
    pub unit_kill_energy_refund_ratio: f32,
    pub building_kill_energy_refund_ratio: f32,
    pub hq_kill_energy_min: f32,
    pub drone_kill_score_mult: f32,
    pub drone_kill_essence_ratio: f32,
    pub module_kill_score_mult: f32,
    pub module_kill_essence_energy_ratio: f32,
    pub special_module_kill_essence_ratio: f32,
    pub node_kill_score: f32,
    pub cascade_kill_reward_mult: f32,
    pub ring3_kill_bonus: f32,
    pub hq_kill_score_by_level: [f32; 3],
    pub hq_kill_essence_base_by_level: [f32; 3],
    pub hq_kill_essence_vault_share: f32,
    pub combat_heat_cluster_radius: f32,
    pub combat_heat_max_spots: usize,
    pub combat_heat_ttl_sec: f32,
    pub turret_autocannon: TurretModeSpec,
    pub turret_plasma: TurretModeSpec,
    pub turret_siege: TurretModeSpec,
}

/// Характеристики одного из 3 режимов Турели.
#[derive(Deserialize)]
pub struct TurretModeSpec {
    pub min_level: u8,
    pub levels: Vec<TurretModeLevelConfig>,
}

/// Параметры выстрела Турели на конкретном уровне режима.
#[derive(Deserialize)]
pub struct TurretModeLevelConfig {
    pub damage: f32,
    pub fire_rate: f32,
    pub range: f32,
    pub shot_cost: f32,
    pub splash_radius: f32,
    pub splash_dmg_ratio: f32,
    pub building_dmg_mult: f32,
}

impl CombatConfig {
    /// Возвращает спецификацию режима Турели (`Autocannon`, `Plasma`, `Siege`).
    pub fn turret_mode(&self, mode: TurretMode) -> &TurretModeSpec {
        match mode {
            TurretMode::Autocannon => &self.turret_autocannon,
            TurretMode::Plasma => &self.turret_plasma,
            TurretMode::Siege => &self.turret_siege,
        }
    }

    /// Возвращает параметры выстрела Турели в режиме `mode` на уровне `level` (`1..=3`).
    pub fn turret_level_stats(&self, mode: TurretMode, level: u8) -> &TurretModeLevelConfig {
        let spec = self.turret_mode(mode);
        let idx = level
            .saturating_sub(spec.min_level)
            .min((spec.levels.len().saturating_sub(1)) as u8) as usize;
        &spec.levels[idx]
    }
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
    /// Возвращает спецификацию модуля `kind` (радиус и массив уровней).
    pub fn spec(&self, kind: BuildingKind) -> &BuildingSpec {
        match kind {
            BuildingKind::Hq => &self.hq,
            BuildingKind::Generator => &self.generator,
            BuildingKind::Turret => &self.turret,
            BuildingKind::Barracks => &self.barracks,
            BuildingKind::Node => &self.node,
            BuildingKind::Engine => &self.engine,
        }
    }

    /// Возвращает характеристики модуля `kind` на уровне `level` (`1..=3`).
    pub fn level(&self, kind: BuildingKind, level: u8) -> &BuildingLevelConfig {
        let spec = self.spec(kind);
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
        let combat_toml = include_str!("../../../../balance/combat.toml");

        let world: WorldConfig =
            toml::from_str(world_toml).expect("balance/world.toml должен быть валидным TOML");
        let buildings: BuildingsConfig = toml::from_str(buildings_toml)
            .expect("balance/buildings.toml должен быть валидным TOML");
        let economy: EconomyConfig =
            toml::from_str(economy_toml).expect("balance/economy.toml должен быть валидным TOML");
        let drones: DronesConfig =
            toml::from_str(drones_toml).expect("balance/drones.toml должен быть валидным TOML");
        let combat: CombatConfig =
            toml::from_str(combat_toml).expect("balance/combat.toml должен быть валидным TOML");

        Self {
            world,
            buildings,
            economy,
            drones,
            combat,
        }
    }
}
