//! Сборщик всех метрик одного сида симуляции (Уровень А из `CoreEvent`,
//! Уровень Б из потиковых срезов `WorldState` и командный слой из `GameCommand`).
//! Живёт строго во внешнем `stratio-sim`, не загрязняя `stratio-core`.

use std::collections::BTreeMap;

use stratio_core::ai::AiState;
use stratio_core::building::BuildingKind;
use stratio_core::combat::{CoreEvent, DamageSource};
use stratio_core::config::BalanceConfig;
use stratio_core::movement;
use stratio_core::world::{GameCommand, WorldState};

/// Окно (в секундах) после последнего получения урона, в течение которого бот считается «в бою».
const COMBAT_ACTIVE_WINDOW_SEC: f32 = 5.0;
/// Доля урона по HQ (`>= 80%`), при которой гибель классифицируется как «чисто дроны» или «турельный дроп».
const PURE_DEATH_CAUSE_RATIO: f32 = 0.80;

/// Агрегированные метрики одного архетипа PvP-ботов за один сид.
pub struct ArchetypeMetrics {
    pub spawns: u32,
    pub deaths: u32,
    pub kills: u32,
    pub final_scores: Vec<f32>,
    pub alive_ticks: u64,
    pub combat_ticks: u64,
    pub top3_ticks: u64,
    /// Нанесённый урон по 6 источникам: `[Raider, Shooter, Titan, Autocannon, Plasma, Siege]`.
    pub damage_by_source: [f64; 6],
    pub lv3_ticks: u64,
    pub lv3_turrets_sum: u64,
    pub lv3_barracks_sum: u64,
    pub lv3_gens_sum: u64,
    pub lv3_nodes_sum: u64,
    pub lv3_engines_sum: u64,
    pub speed_sum: f64,
    /// Строка матрицы убийств: сколько раз этот архетип убил HQ архетипа `j`.
    pub kill_matrix: Vec<u32>,
}

/// Полный набор собранных метрик одного детерминированного сида.
pub struct SeedMetrics {
    pub seed: u64,
    pub total_ticks: u32,
    pub archetypes: Vec<ArchetypeMetrics>,
    pub time_to_lv2_sec: Vec<f32>,
    pub time_to_lv3_sec: Vec<f32>,
    pub lv1_lifetimes_sec: Vec<f32>,
    pub hive_kill_times_sec: Vec<f32>,
    pub hq_kills_by_ring: [u32; 3],
    pub drone_kills_by_ring: [u32; 3],
    pub alive_drones_ticks_by_ring: [u64; 3],
    /// Кросс-кольцевые убийства HQ: `[R2->R1, R3->R2, R3->R1]`.
    pub cross_ring_hq_kills: [u32; 3],
    /// Причина гибели HQ: `[чисто дроны, турельный дроп, комбо]`.
    pub hq_death_cause: [u32; 3],
    pub turret_starved_ticks: u64,
    pub modules_destroyed_direct: u32,
    pub modules_destroyed_cascade: u32,
    pub barracks_destroyed: u32,
    pub engines_destroyed: u32,
    pub pressure_deaths_garrison: u32,
    pub pressure_deaths_squad: u32,
    pub repair_cmds: u32,
    pub teleport_cmds: u32,
    pub squad_order_cmds: u32,
    pub attractors_destroyed: u32,
    pub attractor_ttk_sec: Vec<f32>,
    pub attractor_participants_sum: u32,
    pub hive_kills: u32,
}

/// Внутреннее состояние слежения за одним живым PvP-ботом.
struct BotTrack {
    arch_idx: usize,
    max_hq_level: u8,
    hq_drone_dmg: f32,
    hq_turret_dmg: f32,
    last_score: f32,
    last_survival_sec: f32,
}

/// Внутреннее состояние слежения за одним Аттрактором для расчёта TTK и числа участников.
struct AttractorTrack {
    active_sec: f32,
    participants: u32,
}

/// Потиковый трекер метрик одного сида (существует только во время прогона сида).
pub struct MetricsTracker {
    metrics: SeedMetrics,
    bots: BTreeMap<u32, BotTrack>,
    attractors: BTreeMap<u32, AttractorTrack>,
}

impl ArchetypeMetrics {
    fn new(archetype_count: usize) -> Self {
        Self {
            spawns: 0,
            deaths: 0,
            kills: 0,
            final_scores: Vec::new(),
            alive_ticks: 0,
            combat_ticks: 0,
            top3_ticks: 0,
            damage_by_source: [0.0; 6],
            lv3_ticks: 0,
            lv3_turrets_sum: 0,
            lv3_barracks_sum: 0,
            lv3_gens_sum: 0,
            lv3_nodes_sum: 0,
            lv3_engines_sum: 0,
            speed_sum: 0.0,
            kill_matrix: vec![0; archetype_count],
        }
    }
}

impl MetricsTracker {
    /// Создаёт трекер метрик для сида `seed` с `archetype_count` архетипами из `balance.ai.archetypes`.
    pub fn new(seed: u64, total_ticks: u32, archetype_count: usize) -> Self {
        let mut archetypes = Vec::with_capacity(archetype_count);
        for _ in 0..archetype_count {
            archetypes.push(ArchetypeMetrics::new(archetype_count));
        }
        Self {
            metrics: SeedMetrics {
                seed,
                total_ticks,
                archetypes,
                time_to_lv2_sec: Vec::new(),
                time_to_lv3_sec: Vec::new(),
                lv1_lifetimes_sec: Vec::new(),
                hive_kill_times_sec: Vec::new(),
                hq_kills_by_ring: [0; 3],
                drone_kills_by_ring: [0; 3],
                alive_drones_ticks_by_ring: [0; 3],
                cross_ring_hq_kills: [0; 3],
                hq_death_cause: [0; 3],
                turret_starved_ticks: 0,
                modules_destroyed_direct: 0,
                modules_destroyed_cascade: 0,
                barracks_destroyed: 0,
                engines_destroyed: 0,
                pressure_deaths_garrison: 0,
                pressure_deaths_squad: 0,
                repair_cmds: 0,
                teleport_cmds: 0,
                squad_order_cmds: 0,
                attractors_destroyed: 0,
                attractor_ttk_sec: Vec::new(),
                attractor_participants_sum: 0,
                hive_kills: 0,
            },
            bots: BTreeMap::new(),
            attractors: BTreeMap::new(),
        }
    }

    /// Фиксирует применённую команду ИИ в Фазе 1 тика (командный слой).
    pub fn record_command(&mut self, cmd: &GameCommand, applied: bool) {
        if !applied {
            return;
        }
        match cmd {
            GameCommand::Repair { .. } => self.metrics.repair_cmds += 1,
            GameCommand::BaseTeleport { .. } => self.metrics.teleport_cmds += 1,
            GameCommand::SquadOrderPoint { .. }
            | GameCommand::SquadOrderEntity { .. }
            | GameCommand::SquadRecallHome => self.metrics.squad_order_cmds += 1,
            _ => {}
        }
    }

    /// Разбирает доменные события Уровня А, собранные внутри `step_tick_with_events`.
    pub fn record_events(&mut self, events: &[CoreEvent], ai: &AiState, match_sec: f32) {
        for ev in events {
            match *ev {
                CoreEvent::DamageDealt {
                    attacker_id,
                    victim_id,
                    source,
                    amount,
                    target_is_hq,
                } => {
                    let src_idx = damage_source_index(source);
                    if let Some(arch_idx) = self.bot_arch(attacker_id, ai) {
                        self.metrics.archetypes[arch_idx].damage_by_source[src_idx] +=
                            amount as f64;
                    }
                    if target_is_hq
                        && let Some(vid) = victim_id
                        && let Some(track) = self.bots.get_mut(&vid)
                    {
                        if is_turret_source(source) {
                            track.hq_turret_dmg += amount;
                        } else {
                            track.hq_drone_dmg += amount;
                        }
                    }
                }
                CoreEvent::TurretStarved { .. } => {
                    self.metrics.turret_starved_ticks += 1;
                }
                CoreEvent::ModuleDestroyed {
                    kind, via_cascade, ..
                } => {
                    if via_cascade {
                        self.metrics.modules_destroyed_cascade += 1;
                    } else {
                        self.metrics.modules_destroyed_direct += 1;
                    }
                    match kind {
                        BuildingKind::Barracks => self.metrics.barracks_destroyed += 1,
                        BuildingKind::Engine => self.metrics.engines_destroyed += 1,
                        _ => {}
                    }
                }
                CoreEvent::DroneKilled {
                    killer_id,
                    ring,
                    is_garrison,
                    ..
                } => {
                    let r = (ring as usize).min(2);
                    if killer_id.is_none() {
                        if is_garrison {
                            self.metrics.pressure_deaths_garrison += 1;
                        } else {
                            self.metrics.pressure_deaths_squad += 1;
                        }
                    } else {
                        self.metrics.drone_kills_by_ring[r] += 1;
                    }
                }
                CoreEvent::HqDestroyed {
                    victim_id,
                    killer_id,
                    victim_ring,
                    killer_ring,
                    victim_hq_level,
                    victim_is_hive,
                } => {
                    if victim_is_hive {
                        self.metrics.hive_kills += 1;
                        self.metrics.hive_kill_times_sec.push(match_sec);
                        continue;
                    }
                    let vr = (victim_ring as usize).min(2);
                    self.metrics.hq_kills_by_ring[vr] += 1;

                    if let Some(kr) = killer_ring {
                        match (kr, victim_ring) {
                            (1, 0) => self.metrics.cross_ring_hq_kills[0] += 1,
                            (2, 1) => self.metrics.cross_ring_hq_kills[1] += 1,
                            (2, 0) => self.metrics.cross_ring_hq_kills[2] += 1,
                            _ => {}
                        }
                    }

                    let killer_arch = killer_id.and_then(|kid| self.bot_arch(kid, ai));
                    if let Some(ka) = killer_arch {
                        self.metrics.archetypes[ka].kills += 1;
                    }

                    if let Some(track) = self.bots.remove(&victim_id) {
                        let am = &mut self.metrics.archetypes[track.arch_idx];
                        am.deaths += 1;
                        am.final_scores.push(track.last_score);
                        if victim_hq_level <= 1 {
                            self.metrics.lv1_lifetimes_sec.push(track.last_survival_sec);
                        }
                        if let Some(ka) = killer_arch {
                            self.metrics.archetypes[ka].kill_matrix[track.arch_idx] += 1;
                        }
                        let total_hq_dmg = track.hq_drone_dmg + track.hq_turret_dmg;
                        if total_hq_dmg > 0.0 {
                            let drone_share = track.hq_drone_dmg / total_hq_dmg;
                            let turret_share = track.hq_turret_dmg / total_hq_dmg;
                            if drone_share >= PURE_DEATH_CAUSE_RATIO {
                                self.metrics.hq_death_cause[0] += 1;
                            } else if turret_share >= PURE_DEATH_CAUSE_RATIO {
                                self.metrics.hq_death_cause[1] += 1;
                            } else {
                                self.metrics.hq_death_cause[2] += 1;
                            }
                        }
                    }
                }
            }
        }
    }

    /// Снимает потиковый срез Уровня Б в конце тика (Топ-3, `Combat%`, Lv3-билд, кольца, Аттракторы).
    pub fn record_tick(
        &mut self,
        world: &WorldState,
        ai: &AiState,
        dt_sec: f32,
        balance: &BalanceConfig,
    ) {
        // 1. Обновляем треки живых PvP-ботов и собираем их очки для Топ-3.
        let mut live_scores: Vec<(u32, usize, f32)> = Vec::new();
        for (&base_id, base) in &world.bases {
            if !base.is_bot() {
                continue;
            }
            let Some(arch_idx) = ai.bot_archetype_index(base_id) else {
                continue;
            };
            let hq_lv = base.grid.hq_level();

            let track = self.bots.entry(base_id).or_insert_with(|| {
                self.metrics.archetypes[arch_idx].spawns += 1;
                BotTrack {
                    arch_idx,
                    max_hq_level: 1,
                    hq_drone_dmg: 0.0,
                    hq_turret_dmg: 0.0,
                    last_score: base.score,
                    last_survival_sec: base.survival_sec,
                }
            });
            track.last_score = base.score;
            track.last_survival_sec = base.survival_sec;

            if hq_lv >= 2 && track.max_hq_level < 2 {
                track.max_hq_level = 2;
                self.metrics.time_to_lv2_sec.push(base.survival_sec);
            }
            if hq_lv >= 3 && track.max_hq_level < 3 {
                track.max_hq_level = 3;
                self.metrics.time_to_lv3_sec.push(base.survival_sec);
            }

            let am = &mut self.metrics.archetypes[arch_idx];
            am.alive_ticks += 1;
            if base.combat.last_attacked_sec < COMBAT_ACTIVE_WINDOW_SEC {
                am.combat_ticks += 1;
            }
            am.speed_sum += movement::base_move_speed(&base.grid, balance) as f64;

            if hq_lv >= 3 {
                am.lv3_ticks += 1;
                am.lv3_turrets_sum += base.grid.count_kind(BuildingKind::Turret) as u64;
                am.lv3_barracks_sum += base.grid.count_kind(BuildingKind::Barracks) as u64;
                am.lv3_gens_sum += base.grid.count_kind(BuildingKind::Generator) as u64;
                am.lv3_nodes_sum += base.grid.count_kind(BuildingKind::Node) as u64;
                am.lv3_engines_sum += base.grid.count_kind(BuildingKind::Engine) as u64;
            }
            live_scores.push((base_id, arch_idx, base.score));
        }

        // 2. Ранжируем живых PvP-ботов и начисляем тики Топ-3.
        live_scores.sort_by(|a, b| b.2.total_cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
        for &(_, arch_idx, _) in live_scores.iter().take(3) {
            self.metrics.archetypes[arch_idx].top3_ticks += 1;
        }

        // 3. Подсчитываем живых дронов по 3 кольцам.
        for d in &world.drones.items {
            let r = ring_index(d.x, d.y, balance);
            self.metrics.alive_drones_ticks_by_ring[r] += 1;
        }

        // 4. Отслеживаем жизненный цикл Аттракторов (TTK после конца телеграфа + число участников).
        let mut active_ids = Vec::with_capacity(world.attractors.items.len());
        for attr in &world.attractors.items {
            active_ids.push(attr.id);
            let entry = self
                .attractors
                .entry(attr.id)
                .or_insert(AttractorTrack {
                    active_sec: 0.0,
                    participants: 0,
                });
            if attr.is_active() {
                entry.active_sec += dt_sec;
            }
            entry.participants = attr
                .damage_by_player
                .values()
                .filter(|&&dmg| dmg > 0.0)
                .count() as u32;
        }
        let vanished: Vec<u32> = self
            .attractors
            .keys()
            .copied()
            .filter(|id| !active_ids.contains(id))
            .collect();
        for id in vanished {
            if let Some(tr) = self.attractors.remove(&id) {
                self.metrics.attractors_destroyed += 1;
                self.metrics.attractor_ttk_sec.push(tr.active_sec);
                self.metrics.attractor_participants_sum += tr.participants;
            }
        }
    }

    /// Завершает сид: дописывает финальные очки всех доживших до конца матча ботов.
    pub fn finish(mut self, world: &WorldState) -> SeedMetrics {
        for (&base_id, base) in &world.bases {
            if base.is_bot()
                && let Some(track) = self.bots.get(&base_id)
            {
                self.metrics.archetypes[track.arch_idx]
                    .final_scores
                    .push(base.score);
            }
        }
        self.metrics
    }

    fn bot_arch(&self, player_id: u32, ai: &AiState) -> Option<usize> {
        self.bots
            .get(&player_id)
            .map(|t| t.arch_idx)
            .or_else(|| ai.bot_archetype_index(player_id))
    }
}

fn damage_source_index(source: DamageSource) -> usize {
    match source {
        DamageSource::Raider => 0,
        DamageSource::Shooter => 1,
        DamageSource::Titan => 2,
        DamageSource::TurretAutocannon => 3,
        DamageSource::TurretPlasma => 4,
        DamageSource::TurretSiege => 5,
    }
}

fn is_turret_source(source: DamageSource) -> bool {
    matches!(
        source,
        DamageSource::TurretAutocannon | DamageSource::TurretPlasma | DamageSource::TurretSiege
    )
}

fn ring_index(x: f32, y: f32, balance: &BalanceConfig) -> usize {
    let r = x.hypot(y);
    if r <= balance.world.ring1_radius {
        0
    } else if r <= balance.world.ring2_radius {
        1
    } else {
        2
    }
}
