//! Загрузка централизованного баланса Stratio из `balance/*.toml`.
//! Опирается на docs/architecture.md §3: `BalanceConfig::embedded()` вшивает TOML-файлы
//! при компиляции через `include_str!`, поэтому одинаковые числа работают и на сервере,
//! и в браузерном WASM без доступа к файловой системе.

use serde::Deserialize;

use stratio_types::{BuildingKind, DroneKind, TurretMode};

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
    /// Параметры PvE (разрушаемые Аттракторы с HP и энергетические кристаллы) из `balance/pve.toml`.
    pub pve: PveConfig,
    /// Параметры PvP-ботов, архетипов характера и директора комнаты из `balance/ai.toml`.
    pub ai: AiConfig,
}

/// Сырые тексты 7 файлов `balance/*.toml` для чистого парсинга без доступа к ФС (`AGENTS.md` §5).
/// Позволяет внешнему `stratio-sim` переопределять как все файлы сразу, так и один файл поверх `embedded()`.
pub struct BalanceSources<'a> {
    pub world: &'a str,
    pub buildings: &'a str,
    pub economy: &'a str,
    pub drones: &'a str,
    pub combat: &'a str,
    pub pve: &'a str,
    pub ai: &'a str,
}

/// Поля из `balance/world.toml`, реально используемые в текущем коде (Just-In-Time).
/// Атрибут `#[derive(Deserialize)]` автоматически генерирует код чтения полей из TOML.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorldConfig {
    /// Радиус описанной окружности одного гекса в мировых пикселях.
    pub hex_size: f32,
    /// Внешняя граница Кольца 1 (зона спавна и баз Lv1).
    pub ring1_radius: f32,
    /// Внешняя граница Кольца 2 (зона баз Lv2).
    pub ring2_radius: f32,
    /// Внешняя граница Кольца 3 и всей круглой арены.
    pub map_radius: f32,
    /// Дополнительный радиус обзора базы сверх диска зоны.
    pub base_vision_extra: f32,
    /// Жёсткий лимит игроков в одной комнате.
    pub max_players: usize,
    /// Минимальный радиус спавна баз от центра арены `(0, 0)`.
    pub spawn_min_radius: f32,
    /// Максимальный радиус спавна баз внутри Кольца 1.
    pub spawn_max_radius: f32,
    pub spawn_protection_sec: f32,
    pub hq_upgrade_shield_sec: f32,
    pub max_base_speed: f32,
    pub zone_repulsion_strength: f32,
    pub teleport_mass_cost: f32,
    pub teleport_mass_exp: f32,
    pub teleport_dist_factor: f32,
    pub teleport_charge_sec: f32,
    pub node_vision_extra: f32,
    pub turret_vision_per_turret: f32,
    pub turret_vision_cap: f32,
}

/// Все параметры зданий из `balance/buildings.toml`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuildingsConfig {
    /// Общий множитель цены в Эссенции (`1.45^N`) при постройке Lv1 Узла или Движка.
    pub special_cost_mult: f32,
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
#[serde(deny_unknown_fields)]
pub struct BuildingSpec {
    pub radius: f32,
    /// Постоянная по уровням масса модуля (для `generator`, `node`, `engine`); если `0`, берётся из `levels[i].mass`.
    #[serde(default)]
    pub mass: f32,
    /// Единый интервал выпуска дрона в секундах (задаётся в `[barracks]`).
    #[serde(default)]
    pub spawn_sec: f32,
    pub levels: [BuildingLevelConfig; 3],
}

/// Характеристики одного уровня здания.
/// `#[serde(default)]` подставляет `0.0`, если поле опущено в TOML (например `energy_cap` у Турели).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BuildingLevelConfig {
    /// Стоимость постройки Lv1 или апгрейда на этот уровень в Энергии.
    #[serde(default)]
    pub cost: f32,
    /// Стоимость постройки Lv1 или апгрейда на этот уровень в Эссенции.
    #[serde(default)]
    pub essence_cost: f32,
    /// Максимальный запас здоровья (HP) на этом уровне.
    pub hp: f32,
    /// Поуровневая масса модуля (для `hq`, `turret`, `barracks`; участвует в скорости Движков и цене ТП).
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
    /// Локальный лимит снабжения одной Казармы (`3 / 4 / 6` по уровням).
    #[serde(default)]
    pub supply_cap: u8,
}

/// Параметры экономики из `balance/economy.toml`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EconomyConfig {
    pub starting_energy: f32,
    pub sell_refund_ratio: f32,
    pub essence_sell_refund_ratio: f32,
    pub repair_energy_per_hp: f32,
    pub repair_full_duration_sec: f32,
}

/// Параметры дронов и полярного руления из `balance/drones.toml`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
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
#[serde(deny_unknown_fields)]
pub struct DroneSpec {
    pub cost: f32,
    pub radius: f32,
    pub hp: f32,
    pub damage: f32,
    pub attack_cooldown_sec: f32,
    pub speed: f32,
    #[serde(default)]
    pub range: f32,
    pub aggro_range: f32,
    pub supply_cost: u8,
}

/// Боевые параметры из `balance/combat.toml`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CombatConfig {
    pub raider_fortified_dmg_mult: f32,
    pub raider_generator_dmg_mult: f32,
    pub unit_kill_energy_refund_ratio: f32,
    pub building_kill_energy_refund_ratio: f32,
    pub hq_kill_energy_min: f32,
    pub drone_kill_score_mult: f32,
    pub module_kill_score_mult: f32,
    pub module_kill_essence_score_mult: f32,
    pub special_module_kill_essence_ratio: f32,
    pub cascade_kill_reward_mult: f32,
    pub ring3_kill_bonus: f32,
    pub hq_kill_score_by_level: [f32; 3],
    pub hq_kill_essence_base_by_level: [f32; 3],
    pub hq_kill_essence_vault_share: f32,
    pub turret_autocannon: TurretModeSpec,
    pub turret_plasma: TurretModeSpec,
    pub turret_siege: TurretModeSpec,
}

/// Характеристики одного из 3 режимов Турели.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TurretModeSpec {
    pub levels: Vec<TurretModeLevelConfig>,
}

/// Параметры выстрела Турели на конкретном уровне режима.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TurretModeLevelConfig {
    pub damage: f32,
    pub fire_rate: f32,
    pub range: f32,
    pub shot_cost: f32,
    #[serde(default)]
    pub splash_radius: f32,
    #[serde(default)]
    pub splash_dmg_ratio: f32,
    #[serde(default = "default_one")]
    pub building_dmg_mult: f32,
}

/// Параметры PvE из `balance/pve.toml`: общая формула дележа наград + секции `[attractor]` и `[crystal]`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PveConfig {
    /// Доля PvE-награды (`0.75`), распределяемая пропорционально нанесённому урону (добившему идёт `1.0 - damage_share_ratio`).
    pub damage_share_ratio: f32,
    /// Минимальный вклад урона от `max_hp` (`0.15`), необходимый для участия в дележе `damage_share_ratio`.
    pub min_damage_share_threshold: f32,
    /// Параметры разрушаемых Аттракторов из секции `[attractor]`.
    pub attractor: AttractorConfig,
    /// Параметры энергетических кристаллов из секции `[crystal]`.
    pub crystal: CrystalConfig,
}

/// Параметры разрушаемых энергетических кристаллов (`balance/pve.toml`, секция `[crystal]`).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CrystalConfig {
    pub max_active: usize,
    pub spawn_interval_sec: f32,
    pub min_dist_from_base: f32,
    pub min_spacing: f32,
    pub large_chance: f32,
    pub small_radius: f32,
    pub small_hp: f32,
    pub small_energy: f32,
    pub small_score: f32,
    pub large_radius: f32,
    pub large_hp: f32,
    pub large_energy: f32,
    pub large_score: f32,
}

/// Параметры разрушаемых Аттракторов с HP (`balance/pve.toml`, секция `[attractor]`).
/// Массивы хранят 2 слота `[Кольцо 2, Кольцо 3]` (в Кольце 1 Аттракторов нет).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AttractorConfig {
    pub max_by_ring: [usize; 2],
    pub border_margin: f32,
    pub initial_delay_sec: f32,
    pub spawn_interval_sec: f32,
    pub telegraph_sec: f32,
    pub radius: f32,
    /// Радиус собственной подсветки активного маяка сквозь туман войны.
    pub vision_radius: f32,
    /// Запас HP Аттрактора по кольцам `[Кольцо 2, Кольцо 3]`.
    pub hp_by_ring: [f32; 2],
    /// Награда в Эссенции по кольцам `[Кольцо 2, Кольцо 3]`.
    pub essence_by_ring: [f32; 2],
    /// Награда в Энергии по кольцам `[Кольцо 2, Кольцо 3]`.
    pub energy_by_ring: [f32; 2],
    /// Награда в очках матча по кольцам `[Кольцо 2, Кольцо 3]`.
    pub score_by_ring: [f32; 2],
}

impl AttractorConfig {
    /// Переводит индекс кольца `Attractor.ring` (`1` = Кольцо 2, `2` = Кольцо 3) в индекс массива `[0..2]`.
    pub fn slot_index(ring: u8) -> usize {
        (ring.clamp(1, 2) - 1) as usize
    }
}

/// Параметры ИИ из `balance/ai.toml`: директор комнаты, человеческие тайминги, макро, тактика и архетипы PvP-ботов.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AiConfig {
    /// Параметры директора заполнения комнаты из секции `[director]`.
    pub director: DirectorConfig,
    /// Человеческие тайминги реакции и пороги боеготовности из секции `[pacing]`.
    pub pacing: BotPacingConfig,
    /// Параметры развития базы, энергобаланса и резервов из секции `[base_build]`.
    pub base_build: BotMacroConfig,
    /// Память тумана, веса силы и тактика миссий отряда из секции `[missions]`.
    pub missions: BotMissionsConfig,
    /// Параметры режимов Турелей из секции `[turrets]`.
    pub turrets: BotTurretsConfig,
    /// Параметры позиционирования, кайта, побега и ТП базы из секции `[mobility]`.
    pub mobility: BotMobilityConfig,
    /// Приоритеты выбора модулей под снос и бонус BFS из секции `[target_select]`.
    pub target_select: BotTargetSelectConfig,
    /// Список архетипов PvP-ботов из повторяющихся секций `[[archetypes]]`.
    pub archetypes: Vec<BotArchetypeConfig>,
}

/// Параметры директора заполнения комнаты (`balance/ai.toml`, секция `[director]`).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DirectorConfig {
    /// Целевое суммарное число участников (`люди + PvP-боты`) в комнате.
    pub target_participants: usize,
    pub bot_respawn_sec: f32,
    pub despawn_grace_sec: f32,
}

/// Человеческие тайминги реакции и гистерезис боеготовности (`balance/ai.toml`, секция `[pacing]`).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BotPacingConfig {
    pub decision_interval_sec: f32,
    pub focus_pan_to_base_sec: f32,
    pub focus_pan_to_squad_sec: f32,
    pub build_action_sec: f32,
    pub turret_mode_cooldown_sec: f32,
    pub teleport_cooldown_sec: f32,
    pub combat_ready_enter_hp: f32,
    pub combat_ready_exit_hp: f32,
    pub combat_ready_enter_energy: f32,
    pub max_actions_per_focus: u8,
    pub urgent_return_to_base_sec: f32,
}

/// Параметры развития базы и энергобаланса PvP-бота (`balance/ai.toml`, секция `[base_build]`).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BotMacroConfig {
    pub turret_duty_cycle: f32,
    pub barracks_duty_cycle: f32,
    pub income_margin_range: [f32; 2],
    pub lv1_reserve_cap_ratio: f32,
    pub lv23_reserve_cap_ratio: f32,
    pub idle_reserve_mult: f32,
    pub escape_tp_reserve_ratio: f32,
    pub escape_tp_estimate_dist_px: f32,
    pub early_no_reserve_buildings: usize,
    pub barracks_adapt_interval_sec: f32,
    pub gen_stop_energy_ratio: f32,
    pub repair_hp_range: [f32; 2],
    pub hq_lv2_buildings_range: [usize; 2],
    pub hq_lv2_min_energy_range: [f32; 2],
    pub hq_lv3_buildings_range: [usize; 2],
    pub hq_lv3_min_energy_range: [f32; 2],
    pub hq_emergency_shield_hp: f32,
    pub hq_essence_reserve_ratio_range: [f32; 2],
    pub early_shooter_save_ratio: f32,
    pub engine_min_combat_modules: usize,
    pub engine_per_combat_modules: usize,
    pub engine_build_speed_ratio: f32,
    pub engine_upgrade_speed_ratio: f32,
    pub node_build_max_free_hexes: usize,
    pub engine_low_hex_threshold: usize,
    pub engine_low_hex_penalty: f32,
    pub repair_partial_min_ratio: f32,
}

/// Память тумана войны и тактика миссий отряда (`balance/ai.toml`, секция `[missions]`).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BotMissionsConfig {
    pub memory_ttl_sec: f32,
    pub defense_scan_extra_px: f32,
    pub siege_win_ratio_range: [f32; 2],
    pub retreat_scan_radius: f32,
    pub retreat_power_ratio_range: [f32; 2],
    pub inner_ring_max_depth_range: [f32; 2],
    pub finish_no_retreat_hp: f32,
    pub finish_no_defend_hp: f32,
    pub mission_switch_mult: f32,
    pub mission_hold_defend_sec: f32,
    pub mission_hold_beacon_sec: f32,
    pub mission_hold_siege_sec: f32,
    pub mission_hold_scout_sec: f32,
    pub mission_hold_rally_sec: f32,
    pub order_antispam_dist: f32,
    pub order_antispam_sec: f32,
    pub beacon_telegraph_lead_sec: f32,
    pub siege_min_squad_drones: usize,
    pub garrison_merge_min_drones: usize,
    pub wave_ready_ratio_range: [f32; 2],
    pub beacon_cross_ring_max_dist: f32,
    pub red_fog_scout_max_dist: f32,
    pub crystal_score_range: [f32; 2],
    pub defend_home_window_sec: f32,
}

/// Параметры переключения режимов Турелей (`balance/ai.toml`, секция `[turrets]`).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BotTurretsConfig {
    pub turret_low_energy_ratio: f32,
    pub turret_combat_window_sec: f32,
    pub turret_scan_extra_px: f32,
    pub turret_plasma_swarm_min: usize,
    pub turret_siege_share: f32,
    pub turret_plasma_idle_range: [f32; 2],
    pub turret_plasma_swarm_range: [f32; 2],
    pub recent_enemy_base_memory_sec: f32,
}

/// Параметры позиционирования, кайта, побега и ТП базы (`balance/ai.toml`, секция `[mobility]`).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BotMobilityConfig {
    pub kite_min_speed: f32,
    pub attack_move_min_speed: f32,
    pub attractor_move_max_dist: f32,
    pub enemy_move_max_dist: f32,
    pub attractor_stop_extra_px: f32,
    pub enemy_stop_extra_px: f32,
    pub move_antispam_dist: f32,
    pub tp_vs_move_max_sec: f32,
    pub intermediate_tp_min_gain_px: f32,
    pub max_tp_aim_save_sec: f32,
    pub attack_base_power_mult_range: [f32; 2],
    pub threat_power_mult_range: [f32; 2],
    pub escape_goal_dist_px: f32,
    pub escape_hold_sec: f32,
    pub beacon_rival_memory_sec: f32,
    pub escape_engine_min_speed: f32,
    pub escape_hq_hp_range: [f32; 2],
    pub escape_stronger_scan_extra_px: f32,
    pub escape_stronger_hp: f32,
    pub escape_engine_safe_hp: f32,
    pub escape_combat_window_sec: f32,
    pub escape_damage_taken_ratio: f32,
    pub escape_burst_loss_per_sec: f32,
    pub kite_threat_base_extra_range: [f32; 2],
    pub kite_threat_drone_extra_range: [f32; 2],
    pub kite_step_px: f32,
    pub attack_tp_calm_sec: f32,
    pub attack_tp_post_turret_sec: f32,
    pub teleport_jitter_px: f32,
}

/// Таблица базовых рангов приоритета сноса модулей (`0` = самый важный).
#[derive(Deserialize, Clone, Copy)]
#[serde(deny_unknown_fields)]
pub struct BuildingRanksConfig {
    pub hq: i16,
    pub generator: i16,
    pub turret: i16,
    pub barracks: i16,
    pub node: i16,
    pub engine: i16,
}

impl BuildingRanksConfig {
    /// Возвращает базовый ранг приоритета для указанного типа здания.
    pub fn for_kind(&self, kind: BuildingKind) -> i16 {
        match kind {
            BuildingKind::Hq => self.hq,
            BuildingKind::Generator => self.generator,
            BuildingKind::Turret => self.turret,
            BuildingKind::Barracks => self.barracks,
            BuildingKind::Node => self.node,
            BuildingKind::Engine => self.engine,
        }
    }
}

/// Приоритеты выбора модулей под снос и бонус BFS (`balance/ai.toml`, секция `[target_select]`).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BotTargetSelectConfig {
    pub hq_finish_focus_hp: f32,
    pub max_cascade_rank_bonus: u8,
    pub turret_ranks: BuildingRanksConfig,
    pub drone_ranks: BuildingRanksConfig,
    pub drone_raider_ranks: BuildingRanksConfig,
    pub sniper_ranks: BuildingRanksConfig,
    pub sniper_raider_ranks: BuildingRanksConfig,
}

/// Профиль одного архетипа PvP-бота (`balance/ai.toml`, элемент `[[archetypes]]`).
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BotArchetypeConfig {
    pub id: String,
    pub weight: f32,
    pub role: BotRoleConfig,
    pub character: BotCharacterConfig,
}

/// Структурная роль архетипа: доля турелей, целевая скорость, состав армии и поведенческие флаги.
#[derive(Deserialize, Clone, Copy)]
#[serde(deny_unknown_fields)]
pub struct BotRoleConfig {
    pub turret_share: f32,
    pub target_speed: f32,
    /// Базовые доли `[Рейдер, Стрелок, Титан]`.
    pub army_mix: [f32; 3],
    pub turret_reserve_sec: f32,
    pub uses_reinforce: bool,
    pub prefer_border_camp: bool,
    pub prefer_node_snipe: bool,
}

/// 9 осей характера PvP-бота в диапазоне `0.0..=1.0` (5 макро-векторов и 4 микро-приоритета).
#[derive(Deserialize, Clone, Copy)]
#[serde(deny_unknown_fields)]
pub struct BotCharacterConfig {
    pub expand_drive: f32,
    pub upgrade_drive: f32,
    pub greed: f32,
    pub mobility_drive: f32,
    pub tech_rush: f32,
    pub aggression: f32,
    pub preservation: f32,
    pub opportunism: f32,
    pub risk_tolerance: f32,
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
        let min_level = match mode {
            TurretMode::Autocannon => 1,
            TurretMode::Plasma => 2,
            TurretMode::Siege => 3,
        };
        let idx = level
            .saturating_sub(min_level)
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

    /// Возвращает физическую массу модуля `kind` на уровне `level` (`1..=3`).
    /// Если у уровня задана собственная `mass > 0`, берётся она; иначе — постоянная `spec.mass`.
    pub fn mass(&self, kind: BuildingKind, level: u8) -> f32 {
        let spec = self.spec(kind);
        let lv = &spec.levels[(level.clamp(1, 3) - 1) as usize];
        if lv.mass > 0.0 { lv.mass } else { spec.mass }
    }
}

impl BalanceSources<'static> {
    /// Возвращает вшитые на этапе компиляции тексты всех 7 файлов `balance/*.toml`.
    pub fn embedded() -> Self {
        Self {
            world: include_str!("../../../balance/world.toml"),
            buildings: include_str!("../../../balance/buildings.toml"),
            economy: include_str!("../../../balance/economy.toml"),
            drones: include_str!("../../../balance/drones.toml"),
            combat: include_str!("../../../balance/combat.toml"),
            pve: include_str!("../../../balance/pve.toml"),
            ai: include_str!("../../../balance/ai.toml"),
        }
    }
}

impl BalanceConfig {
    /// Собирает конфиг баланса из вшитых на этапе компиляции файлов `balance/*.toml`.
    pub fn embedded() -> Self {
        Self::from_toml_sources(&BalanceSources::embedded())
            .expect("вшитые файлы balance/*.toml должны быть валидными")
    }

    /// Парсит конфиг баланса из переданных строк TOML без доступа к файловой системе.
    /// При ошибке (или опечатке в ключе благодаря `deny_unknown_fields`) возвращает имя файла и причину.
    pub fn from_toml_sources(sources: &BalanceSources<'_>) -> Result<Self, String> {
        Ok(Self {
            world: parse_toml("world.toml", sources.world)?,
            buildings: parse_toml("buildings.toml", sources.buildings)?,
            economy: parse_toml("economy.toml", sources.economy)?,
            drones: parse_toml("drones.toml", sources.drones)?,
            combat: parse_toml("combat.toml", sources.combat)?,
            pve: parse_toml("pve.toml", sources.pve)?,
            ai: parse_toml("ai.toml", sources.ai)?,
        })
    }
}

/// Значение по умолчанию `1.0` для множителей урона (`serde(default = "default_one")`).
fn default_one() -> f32 {
    1.0
}

/// Парсит один TOML-текст в целевую структуру и добавляет имя файла к тексту ошибки.
fn parse_toml<T: serde::de::DeserializeOwned>(file_name: &str, text: &str) -> Result<T, String> {
    toml::from_str(text).map_err(|err| format!("balance/{file_name}: {err}"))
}
