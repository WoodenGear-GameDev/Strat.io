//! Потоковый JSONL-логгер (`--jsonl <path>`) для детального разбора одного матча.
//! Опирается на PROTOTYPE_SIMULATION_AND_LOGGING.md §3.3 в чистой терминологии Stratio:
//! авто-ротация файла, потоковые `meta`/`action`/`milestone`/`death` и 5-секундные окна.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use stratio_core::ai::AiState;
use stratio_core::building::BuildingKind;
use stratio_core::combat::{CoreEvent, DamageSource};
use stratio_core::config::BalanceConfig;
use stratio_core::world::{GameCommand, WorldState};

/// Период сброса окон `combat_window` и `snapshot` в тиках (`100` тиков = `5.0` с при `20` Гц).
const WINDOW_EVERY_TICKS: u32 = 100;

/// Одна JSONL-запись (тег `"kind"` добавляется автоматически в `snake_case`).
#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum LogRecord<'a> {
    Meta {
        seed: u64,
        tick_rate: f32,
        spawn_protection_sec: f32,
    },
    Action {
        tick: u32,
        sec: f32,
        player_id: u32,
        archetype: &'a str,
        cmd: &'a str,
        ring: u8,
    },
    Milestone {
        tick: u32,
        sec: f32,
        player_id: u32,
        archetype: &'a str,
        event: &'a str,
        value: u8,
    },
    Death {
        tick: u32,
        sec: f32,
        victim_id: u32,
        victim_arch: &'a str,
        victim_is_hive: bool,
        victim_ring: u8,
        victim_hq_level: u8,
        killer_id: Option<u32>,
        killer_arch: &'a str,
        killer_ring: Option<u8>,
    },
    CombatWindow {
        tick: u32,
        sec: f32,
        damage_by_source: [f32; 6],
        drone_kills: u32,
        module_destroys: u32,
        turret_starved: u32,
    },
    Snapshot {
        tick: u32,
        sec: f32,
        participants: Vec<ParticipantSnap>,
    },
}

/// Компактный срез одного живого участника в 5-секундном `snapshot`.
#[derive(Serialize)]
struct ParticipantSnap {
    id: u32,
    role: &'static str,
    archetype: String,
    hq_level: u8,
    ring: u8,
    radius: f32,
    score: f32,
    kills: u32,
    energy: f32,
    essence: f32,
    /// Счётчики модулей: `[Turrets, Barracks, Generators, Nodes, Engines]`.
    buildings: [usize; 5],
    drones: usize,
}

/// Буферизованный JSONL-логгер одного сида с авто-ротацией и 5-секундными окнами.
pub struct JsonlLogger {
    writer: BufWriter<File>,
    last_rings: BTreeMap<u32, u8>,
    last_hq_levels: BTreeMap<u32, u8>,
    win_damage: [f32; 6],
    win_drone_kills: u32,
    win_module_destroys: u32,
    win_turret_starved: u32,
}

impl JsonlLogger {
    /// Открывает файл `path` (с авто-ротацией существующего непустого файла) и пишет строку `meta`.
    pub fn create(
        path: &Path,
        seed: u64,
        tick_rate: f32,
        balance: &BalanceConfig,
    ) -> Result<Self, String> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)
                .map_err(|err| format!("создание {}: {err}", parent.display()))?;
        }
        rotate_if_non_empty(path)?;

        let file = File::create(path).map_err(|err| format!("создание {}: {err}", path.display()))?;
        let mut logger = Self {
            writer: BufWriter::new(file),
            last_rings: BTreeMap::new(),
            last_hq_levels: BTreeMap::new(),
            win_damage: [0.0; 6],
            win_drone_kills: 0,
            win_module_destroys: 0,
            win_turret_starved: 0,
        };
        logger.write_line(&LogRecord::Meta {
            seed,
            tick_rate,
            spawn_protection_sec: balance.world.spawn_protection_sec,
        });
        logger.flush();
        Ok(logger)
    }

    /// Записывает применённую команду ИИ как потоковое событие `action`.
    pub fn record_command(
        &mut self,
        tick: u32,
        sec: f32,
        player_id: u32,
        cmd: &GameCommand,
        applied: bool,
        world: &WorldState,
        ai: &AiState,
        balance: &BalanceConfig,
    ) {
        if !applied {
            return;
        }
        let Some(cmd_name) = command_label(cmd) else {
            return;
        };
        let Some(base) = world.bases.get(&player_id) else {
            return;
        };
        let arch = archetype_name(player_id, base.is_hive(), ai, balance);
        let ring = ring_index(base.x, base.y, balance);
        self.write_line(&LogRecord::Action {
            tick,
            sec,
            player_id,
            archetype: arch,
            cmd: cmd_name,
            ring,
        });
    }

    /// Обрабатывает события тика: накапливает `combat_window` и сразу пишет `death` с `flush()`.
    pub fn record_events(
        &mut self,
        tick: u32,
        sec: f32,
        events: &[CoreEvent],
        ai: &AiState,
        balance: &BalanceConfig,
    ) {
        for ev in events {
            match *ev {
                CoreEvent::DamageDealt { source, amount, .. } => {
                    self.win_damage[damage_source_index(source)] += amount;
                }
                CoreEvent::DroneKilled { .. } => self.win_drone_kills += 1,
                CoreEvent::ModuleDestroyed { .. } => self.win_module_destroys += 1,
                CoreEvent::TurretStarved { .. } => self.win_turret_starved += 1,
                CoreEvent::HqDestroyed {
                    victim_id,
                    killer_id,
                    victim_ring,
                    killer_ring,
                    victim_hq_level,
                    victim_is_hive,
                } => {
                    let victim_arch = archetype_name(victim_id, victim_is_hive, ai, balance);
                    let killer_arch = killer_id
                        .map(|kid| archetype_name(kid, false, ai, balance))
                        .unwrap_or("none");
                    self.write_line(&LogRecord::Death {
                        tick,
                        sec,
                        victim_id,
                        victim_arch,
                        victim_is_hive,
                        victim_ring,
                        victim_hq_level,
                        killer_id,
                        killer_arch,
                        killer_ring,
                    });
                    self.last_rings.remove(&victim_id);
                    self.last_hq_levels.remove(&victim_id);
                    self.flush();
                }
            }
        }
    }

    /// Проверяет переходы `milestone` (`ring_change`, `hq_upgrade`) и раз в 5 с сбрасывает окна.
    pub fn record_tick(
        &mut self,
        tick: u32,
        sec: f32,
        world: &WorldState,
        ai: &AiState,
        balance: &BalanceConfig,
    ) {
        for (&id, base) in &world.bases {
            if !base.is_bot() {
                continue;
            }
            let arch = archetype_name(id, false, ai, balance);
            let ring = ring_index(base.x, base.y, balance);
            if let Some(&prev_ring) = self.last_rings.get(&id)
                && prev_ring != ring
            {
                self.write_line(&LogRecord::Milestone {
                    tick,
                    sec,
                    player_id: id,
                    archetype: arch,
                    event: "ring_change",
                    value: ring,
                });
            }
            self.last_rings.insert(id, ring);

            let hq_lv = base.grid.hq_level();
            if let Some(&prev_lv) = self.last_hq_levels.get(&id)
                && hq_lv > prev_lv
            {
                self.write_line(&LogRecord::Milestone {
                    tick,
                    sec,
                    player_id: id,
                    archetype: arch,
                    event: "hq_upgrade",
                    value: hq_lv,
                });
            }
            self.last_hq_levels.insert(id, hq_lv);
        }

        if tick.is_multiple_of(WINDOW_EVERY_TICKS) {
            self.flush_window(tick, sec, world, ai, balance);
        }
    }

    /// Финализирует файл при завершении матча.
    pub fn finish(&mut self) {
        self.flush();
    }

    fn flush_window(
        &mut self,
        tick: u32,
        sec: f32,
        world: &WorldState,
        ai: &AiState,
        balance: &BalanceConfig,
    ) {
        self.write_line(&LogRecord::CombatWindow {
            tick,
            sec,
            damage_by_source: self.win_damage,
            drone_kills: self.win_drone_kills,
            module_destroys: self.win_module_destroys,
            turret_starved: self.win_turret_starved,
        });
        self.win_damage = [0.0; 6];
        self.win_drone_kills = 0;
        self.win_module_destroys = 0;
        self.win_turret_starved = 0;

        let mut drone_counts: BTreeMap<u32, usize> = BTreeMap::new();
        for d in &world.drones.items {
            *drone_counts.entry(d.owner_id).or_insert(0) += 1;
        }

        let mut participants = Vec::with_capacity(world.bases.len());
        for (&id, base) in &world.bases {
            let role = if base.is_hive() {
                "hive"
            } else if base.is_bot() {
                "bot"
            } else {
                "human"
            };
            participants.push(ParticipantSnap {
                id,
                role,
                archetype: archetype_name(id, base.is_hive(), ai, balance).to_string(),
                hq_level: base.grid.hq_level(),
                ring: ring_index(base.x, base.y, balance),
                radius: base.x.hypot(base.y),
                score: base.score,
                kills: base.kills,
                energy: base.economy.energy,
                essence: base.economy.essence,
                buildings: [
                    base.grid.count_kind(BuildingKind::Turret),
                    base.grid.count_kind(BuildingKind::Barracks),
                    base.grid.count_kind(BuildingKind::Generator),
                    base.grid.count_kind(BuildingKind::Node),
                    base.grid.count_kind(BuildingKind::Engine),
                ],
                drones: drone_counts.get(&id).copied().unwrap_or(0),
            });
        }
        self.write_line(&LogRecord::Snapshot {
            tick,
            sec,
            participants,
        });
        self.flush();
    }

    fn write_line(&mut self, record: &LogRecord<'_>) {
        if let Ok(line) = serde_json::to_string(record) {
            let _ = writeln!(self.writer, "{line}");
        }
    }

    fn flush(&mut self) {
        let _ = self.writer.flush();
    }
}

/// Переименовывает существующий непустой файл в `<имя>_<unix_sec>.<расширение>`.
fn rotate_if_non_empty(path: &Path) -> Result<(), String> {
    let Ok(meta) = fs::metadata(path) else {
        return Ok(());
    };
    if meta.len() == 0 {
        return Ok(());
    }
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("sim");
    let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("jsonl");
    let rotated = path.with_file_name(format!("{stem}_{ts}.{ext}"));
    fs::rename(path, &rotated).map_err(|err| format!("ротация {}: {err}", path.display()))
}

fn command_label(cmd: &GameCommand) -> Option<&'static str> {
    match cmd {
        GameCommand::Build { .. } => Some("build"),
        GameCommand::Upgrade { .. } => Some("upgrade"),
        GameCommand::Repair { .. } => Some("repair"),
        GameCommand::Sell { .. } => Some("sell"),
        GameCommand::BaseTeleport { .. } => Some("teleport"),
        GameCommand::BaseMove { .. } => Some("base_move"),
        GameCommand::SquadOrderPoint { .. } | GameCommand::SquadOrderEntity { .. } => {
            Some("squad_order")
        }
        GameCommand::SquadRecallHome => Some("squad_recall"),
        _ => None,
    }
}

fn archetype_name<'a>(
    player_id: u32,
    is_hive: bool,
    ai: &AiState,
    balance: &'a BalanceConfig,
) -> &'a str {
    if is_hive {
        return "hive";
    }
    ai.bot_archetype_index(player_id)
        .and_then(|idx| balance.ai.archetypes.get(idx))
        .map_or("unknown", |a| a.id.as_str())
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

fn ring_index(x: f32, y: f32, balance: &BalanceConfig) -> u8 {
    let r = x.hypot(y);
    if r <= balance.world.ring1_radius {
        0
    } else if r <= balance.world.ring2_radius {
        1
    } else {
        2
    }
}
