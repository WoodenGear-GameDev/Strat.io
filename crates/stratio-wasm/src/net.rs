//! Сетевой мост браузерного WASM (`NetClient`): конечный автомат `NetSession`,
//! двухслойный предикт (`ServerTruth` + `PredictedState`), единая очередь `pending`,
//! ограниченные буферы боевых событий и полный сброс `MatchData`.
//! Опирается на docs/network_and_meta.md §1 и docs/client_and_controls.md §1.

use std::collections::VecDeque;

use stratio_core::BalanceConfig;
use stratio_core::arena;
use stratio_core::building::{self, BaseAction, BaseGrid, Building, ModuleState, RepairProgress};
use stratio_core::economy::EconomyState;
use stratio_core::movement;
use stratio_protocol::{
    AttractorSnapshot, BaseSnapshot, ClientMsg, CrystalSnapshot, DroneSnapshot, ErrorCode,
    HitscanShot, LeaderboardEntry, MeleeHit, PROTOCOL_VERSION, RedFogMarker, RewardBurst,
    ServerMetrics, ServerMsg, ShieldSnapshot, WorldSnapshot,
};
use stratio_types::{BuildingKind, OrderTarget, WeaponType};

const MAX_QUEUE_LEN: usize = 64;
/// Потолок накопленных боевых событий при свёрнутой вкладке (защита от утечки памяти).
const MAX_PENDING_FX_EVENTS: usize = 128;
const TELEPORT_SNAP_JUMP_DIST: f32 = 120.0;
const TELEPORT_DONE_MIN_DIST: f32 = 40.0;

/// Итоговая статистика завершённого матча (хранится структурированно для экрана Game Over).
#[derive(Clone)]
pub struct GameOverData {
    pub killer: String,
    pub score: u32,
    pub survival_sec: u32,
    pub kills: u32,
    pub buildings_destroyed: u32,
}

/// Конечный автомат сетевой сессии (команды разрешены только в `Active`).
pub enum NetSession {
    Disconnected,
    Joining,
    Active { player_id: u32, centered_once: bool },
    GameOver(GameOverData),
}

/// Состояние Гиперпрыжка базы на клиенте (для мгновенного отклика при пинге `200+` мс).
#[derive(Clone, Copy, Default)]
pub enum TeleportState {
    #[default]
    Idle,
    Pending { target_x: f32, target_y: f32 },
    Charging { target_x: f32, target_y: f32, remaining_sec: f32 },
}

/// Единая команда клиентского предикта, ожидающая подтверждения по `last_ack_seq`.
#[derive(Clone, Copy)]
pub enum PredictedCmd {
    Base(BaseAction),
    SquadOrder(Option<(f32, f32)>),
    SquadRecallHome,
    SetAutoReinforce(bool),
    BaseOrder(Option<(f32, f32)>),
    Teleport { target_x: f32, target_y: f32 },
}

/// Последнее подтверждённое сервером состояние игрока (обновляется ТОЛЬКО при приходе `WorldSnapshot`).
pub struct ServerTruth {
    pub base: BaseGrid,
    pub economy: EconomyState,
    pub base_origin: (f32, f32),
    pub squad_target: Option<(f32, f32)>,
    pub base_target: Option<(f32, f32)>,
    pub auto_reinforce: bool,
    pub teleport: TeleportState,
    pub last_ack_seq: u32,
    pub server_tick: u32,
}

/// Рабочее состояние для рендера, ввода и HUD (`ServerTruth` + проигрывание `pending`).
pub struct PredictedState {
    pub base: BaseGrid,
    pub economy: EconomyState,
    pub base_origin: (f32, f32),
    pub squad_target: Option<(f32, f32)>,
    pub base_target: Option<(f32, f32)>,
    pub auto_reinforce: bool,
    pub teleport: TeleportState,
}

/// Результат разбора входящего пакета сервера.
#[derive(Default)]
pub struct PacketOutcome {
    pub changed: bool,
    pub recenter_camera: bool,
    pub base_jumped: bool,
    pub squad_cleared: bool,
    pub error_toast: Option<String>,
}

/// Все мировые данные текущего матча (сбрасываются целиком при переподключении/разрыве).
#[derive(Default)]
pub struct MatchData {
    pub server_tick: u32,
    /// Сколько секунд прошло на клиенте с прихода последнего `WorldSnapshot` (для плавных 60 FPS таймеров).
    pub since_snapshot_sec: f32,
    /// Точный TPS сервера, присланный в последнем `ServerMsg::Pong`.
    pub server_tps: f32,
    pub score: u32,
    pub under_attack: bool,
    pub my_shield: Option<ShieldSnapshot>,
    pub my_zone_radius: f32,
    pub other_bases: Vec<BaseSnapshot>,
    pub drones: Vec<DroneSnapshot>,
    pub attractors: Vec<AttractorSnapshot>,
    pub crystals: Vec<CrystalSnapshot>,
    pub hitscan_shots: Vec<HitscanShot>,
    pub melee_hits: Vec<MeleeHit>,
    pub reward_bursts: Vec<RewardBurst>,
    pub red_fog: Vec<RedFogMarker>,
    pub leaderboard: Vec<LeaderboardEntry>,
}

/// Команда управления отрядом для отправки с `seq` и клиентским предиктом цели.
#[derive(Clone, Copy)]
pub enum SquadCmd {
    Order(OrderTarget),
    RecallHome,
}

pub struct NetClient {
    pub session: NetSession,
    pub data: MatchData,
    pub my_nickname: String,
    pub rtt_ms: Option<u32>,
    pub server_metrics: ServerMetrics,
    pub last_error: Option<String>,
    server_truth: ServerTruth,
    default_zone_radius: f32,
    next_seq: u32,
    pending: VecDeque<(u32, PredictedCmd)>,
    outbox: VecDeque<Vec<u8>>,
}

impl ServerTruth {
    pub fn new(balance: &BalanceConfig) -> Self {
        Self {
            base: BaseGrid::new(balance),
            economy: EconomyState::new(balance),
            base_origin: (0.0, 0.0),
            squad_target: None,
            base_target: None,
            auto_reinforce: true,
            teleport: TeleportState::Idle,
            last_ack_seq: 0,
            server_tick: 0,
        }
    }
}

impl PredictedState {
    pub fn new(balance: &BalanceConfig) -> Self {
        Self {
            base: BaseGrid::new(balance),
            economy: EconomyState::new(balance),
            base_origin: (0.0, 0.0),
            squad_target: None,
            base_target: None,
            auto_reinforce: true,
            teleport: TeleportState::Idle,
        }
    }

    pub fn is_teleporting(&self) -> bool {
        !matches!(self.teleport, TeleportState::Idle)
    }
}

impl NetClient {
    pub fn new(balance: &BalanceConfig) -> Self {
        let default_zone_radius = arena::zone_radius(1, balance);
        let data = MatchData { my_zone_radius: default_zone_radius, ..MatchData::default() };
        Self {
            session: NetSession::Disconnected,
            data,
            my_nickname: String::new(),
            rtt_ms: None,
            server_metrics: ServerMetrics::default(),
            last_error: None,
            server_truth: ServerTruth::new(balance),
            default_zone_radius,
            next_seq: 1,
            pending: VecDeque::new(),
            outbox: VecDeque::new(),
        }
    }

    pub fn start_online(&mut self, nickname: &str, join_token: &str, balance: &BalanceConfig) {
        self.reset_state(NetSession::Joining, balance);
        self.my_nickname = nickname.to_string();
        self.push_raw(&ClientMsg::Join {
            protocol_version: PROTOCOL_VERSION,
            join_token: join_token.to_string(),
        });
    }

    pub fn on_disconnect(&mut self, balance: &BalanceConfig) {
        // Сервер закрывает WS сразу после `GameOver` — сохраняем экран итогов матча.
        let next = match std::mem::replace(&mut self.session, NetSession::Disconnected) {
            NetSession::GameOver(data) => NetSession::GameOver(data),
            _ => NetSession::Disconnected,
        };
        self.reset_state(next, balance);
    }

    pub fn is_active(&self) -> bool {
        matches!(self.session, NetSession::Active { .. })
    }

    pub fn my_player_id(&self) -> Option<u32> {
        match self.session {
            NetSession::Active { player_id, .. } => Some(player_id),
            _ => None,
        }
    }

    pub fn last_ack_seq(&self) -> u32 {
        self.server_truth.last_ack_seq
    }

    pub fn pending_count(&self) -> u32 {
        self.pending.len() as u32
    }

    pub fn take_outgoing(&mut self) -> Option<Vec<u8>> {
        self.outbox.pop_front()
    }

    pub fn build_ping(now_ms: u32) -> Vec<u8> {
        stratio_protocol::encode_client(&ClientMsg::Ping { client_ts_ms: now_ms }).unwrap_or_default()
    }

    pub fn queue_base_action(&mut self, action: BaseAction) {
        if !self.is_active() {
            return;
        }
        let seq = self.push_pending(PredictedCmd::Base(action));
        let msg = match action {
            BaseAction::Build(slot, kind) => ClientMsg::Build { seq, slot, kind },
            BaseAction::Upgrade(slot) => ClientMsg::Upgrade { seq, slot },
            BaseAction::Repair(slot) => ClientMsg::Repair { seq, slot },
            BaseAction::Sell(slot) => ClientMsg::Sell { seq, slot },
            BaseAction::SetBarracksMode(slot, drone_kind) => {
                ClientMsg::SetBarracksMode { seq, slot, drone_kind }
            }
            BaseAction::SetTurretMode(slot, mode) => ClientMsg::SetTurretMode { seq, slot, mode },
        };
        self.push_raw(&msg);
    }

    pub fn send_squad_order(&mut self, target_xy: Option<(f32, f32)>, cmd: SquadCmd) {
        if !self.is_active() {
            return;
        }
        let pcmd = match cmd {
            SquadCmd::Order(_) => PredictedCmd::SquadOrder(target_xy),
            SquadCmd::RecallHome => PredictedCmd::SquadRecallHome,
        };
        let seq = self.push_pending(pcmd);
        let msg = match cmd {
            SquadCmd::Order(target) => ClientMsg::SquadOrder { seq, target },
            SquadCmd::RecallHome => ClientMsg::SquadRecallHome { seq },
        };
        self.push_raw(&msg);
    }

    pub fn send_auto_reinforce(&mut self, enabled: bool) {
        if !self.is_active() {
            return;
        }
        let seq = self.push_pending(PredictedCmd::SetAutoReinforce(enabled));
        self.push_raw(&ClientMsg::SquadSetAutoReinforce { seq, enabled });
    }

    pub fn send_base_order(&mut self, target_xy: Option<(f32, f32)>, order: Option<OrderTarget>) {
        if !self.is_active() {
            return;
        }
        let seq = self.push_pending(PredictedCmd::BaseOrder(target_xy));
        self.push_raw(&ClientMsg::BaseOrder { seq, target: order });
    }

    pub fn send_base_teleport(&mut self, x: f32, y: f32) {
        if !self.is_active() {
            return;
        }
        let seq = self.push_pending(PredictedCmd::Teleport { target_x: x, target_y: y });
        self.push_raw(&ClientMsg::BaseTeleport { seq, x, y });
    }

    pub fn send_teleport_aim(&mut self, active: bool) {
        if !self.is_active() {
            return;
        }
        let seq = self.next_seq;
        self.next_seq = self.next_seq.wrapping_add(1);
        self.push_raw(&ClientMsg::SetTeleportAim { seq, active });
    }

    pub fn on_server_packet(
        &mut self,
        bytes: &[u8],
        now_ms: u32,
        pred: &mut PredictedState,
        balance: &BalanceConfig,
    ) -> PacketOutcome {
        let Ok(msg) = stratio_protocol::decode_server(bytes) else {
            return PacketOutcome::default();
        };
        match msg {
            ServerMsg::Welcome { player_id, .. } => {
                self.session = NetSession::Active { player_id, centered_once: false };
                PacketOutcome::default()
            }
            ServerMsg::Pong { client_ts_ms, server_tps, metrics, .. } => {
                self.rtt_ms = Some(now_ms.saturating_sub(client_ts_ms));
                self.data.server_tps = server_tps;
                self.server_metrics = metrics;
                PacketOutcome::default()
            }
            ServerMsg::MatchLeaderboard { entries } => {
                self.data.leaderboard = entries;
                PacketOutcome::default()
            }
            ServerMsg::GameOver { score, survival_sec, kills, buildings_destroyed, killer_name } => {
                let killer = killer_name.unwrap_or_else(|| "Арена".to_string());
                self.session = NetSession::GameOver(GameOverData {
                    killer,
                    score,
                    survival_sec,
                    kills,
                    buildings_destroyed,
                });
                PacketOutcome { changed: true, ..PacketOutcome::default() }
            }
            ServerMsg::ActionError { seq, code } => {
                let msg = format_error_code(code, seq);
                self.last_error = Some(msg.clone());
                if seq > 0 {
                    self.pending.retain(|(s, _)| *s != seq);
                    let had_squad = pred.squad_target.is_some();
                    *pred = rebuild_predicted(&self.server_truth, &self.pending, balance);
                    let squad_cleared = had_squad && pred.squad_target.is_none();
                    return PacketOutcome {
                        changed: true,
                        squad_cleared,
                        error_toast: Some(msg),
                        ..PacketOutcome::default()
                    };
                }
                PacketOutcome {
                    error_toast: Some(msg),
                    ..PacketOutcome::default()
                }
            }
            ServerMsg::Snapshot(snap) => {
                let had_squad = pred.squad_target.is_some();
                let out = self.apply_snapshot_packet(snap, pred, balance);
                let mut result = out;
                result.squad_cleared = had_squad && pred.squad_target.is_none();
                result
            }
        }
    }

    fn apply_snapshot_packet(
        &mut self,
        snap: WorldSnapshot,
        pred: &mut PredictedState,
        balance: &BalanceConfig,
    ) -> PacketOutcome {
        self.data.server_tick = snap.tick;
        self.data.since_snapshot_sec = 0.0;
        self.data.score = snap.score;
        self.data.under_attack = snap.under_attack;
        self.data.drones = snap.drones;
        self.data.attractors = snap.attractors;
        self.data.crystals = snap.crystals;
        push_capped(&mut self.data.hitscan_shots, snap.hitscan_shots);
        push_capped(&mut self.data.melee_hits, snap.melee_hits);
        push_capped(&mut self.data.reward_bursts, snap.reward_bursts);
        self.data.red_fog = snap.red_fog;
        self.data.other_bases.clear();

        self.server_truth.economy = EconomyState::from_values(snap.energy, snap.essence);
        self.server_truth.auto_reinforce = snap.auto_reinforce;
        self.server_truth.squad_target = snap.squad_target;
        self.server_truth.base_target = snap.base_target;
        self.server_truth.last_ack_seq = snap.last_ack_seq;
        self.server_truth.server_tick = snap.tick;

        let my_id = self.my_player_id();
        let prev_origin = self.server_truth.base_origin;
        let prev_tp_busy = !matches!(self.server_truth.teleport, TeleportState::Idle);
        let mut out = PacketOutcome { changed: true, ..PacketOutcome::default() };

        for entry in snap.bases {
            if Some(entry.player_id) == my_id {
                self.server_truth.base_origin = (entry.x, entry.y);
                self.data.my_shield = entry.shield;
                self.data.my_zone_radius = entry.zone_radius;
                self.server_truth.teleport = match entry.teleport {
                    Some(tp) if tp.target.is_some() => {
                        let (target_x, target_y) = tp.target.unwrap();
                        TeleportState::Charging { target_x, target_y, remaining_sec: tp.remaining_sec }
                    }
                    _ => TeleportState::Idle,
                };
                let curr_tp_busy = !matches!(self.server_truth.teleport, TeleportState::Idle);
                let dist = (entry.x - prev_origin.0).hypot(entry.y - prev_origin.1);
                if let NetSession::Active { centered_once, .. } = &mut self.session {
                    out.recenter_camera = !*centered_once;
                    let tp_done = prev_tp_busy && !curr_tp_busy && dist > TELEPORT_DONE_MIN_DIST;
                    out.base_jumped =
                        *centered_once && (tp_done || dist > TELEPORT_SNAP_JUMP_DIST);
                    *centered_once = true;
                }
                apply_my_base_snapshot(&entry, &mut self.server_truth.base, balance);
            } else {
                self.data.other_bases.push(entry);
            }
        }

        self.pending.retain(|(seq, _)| *seq > snap.last_ack_seq);
        *pred = rebuild_predicted(&self.server_truth, &self.pending, balance);
        out
    }

    fn reset_state(&mut self, next_session: NetSession, balance: &BalanceConfig) {
        self.session = next_session;
        self.data = MatchData { my_zone_radius: self.default_zone_radius, ..MatchData::default() };
        self.server_truth = ServerTruth::new(balance);
        self.rtt_ms = None;
        self.server_metrics = ServerMetrics::default();
        self.last_error = None;
        self.pending.clear();
        self.outbox.clear();
    }

    fn push_pending(&mut self, cmd: PredictedCmd) -> u32 {
        let seq = self.next_seq;
        self.next_seq = self.next_seq.wrapping_add(1);
        if self.pending.len() >= MAX_QUEUE_LEN {
            self.pending.pop_front();
        }
        self.pending.push_back((seq, cmd));
        seq
    }

    fn push_raw(&mut self, msg: &ClientMsg) {
        if let Ok(bytes) = stratio_protocol::encode_client(msg) {
            if self.outbox.len() >= MAX_QUEUE_LEN {
                self.outbox.pop_front();
            }
            self.outbox.push_back(bytes);
        }
    }
}

/// Детерминированный пересчёт `PredictedState` от последнего подтверждённого `ServerTruth`
/// с последовательным проигрыванием очереди неподтверждённых команд `pending`.
fn rebuild_predicted(
    truth: &ServerTruth,
    pending: &VecDeque<(u32, PredictedCmd)>,
    balance: &BalanceConfig,
) -> PredictedState {
    let mut p = PredictedState {
        base: truth.base.clone(),
        economy: truth.economy,
        base_origin: truth.base_origin,
        squad_target: truth.squad_target,
        base_target: truth.base_target,
        auto_reinforce: truth.auto_reinforce,
        teleport: truth.teleport,
    };

    for &(_, cmd) in pending {
        match cmd {
            PredictedCmd::Base(action) => {
                let is_teleporting = p.is_teleporting();
                if let Ok(outcome) = building::apply_base_action(
                    &mut p.base,
                    &mut p.economy,
                    is_teleporting,
                    action,
                    balance,
                ) && outcome.upgraded_hq
                {
                    p.squad_target = None;
                    p.base_target = None;
                }
            }
            PredictedCmd::SquadOrder(xy) => p.squad_target = xy,
            PredictedCmd::SquadRecallHome => p.squad_target = None,
            PredictedCmd::SetAutoReinforce(enabled) => p.auto_reinforce = enabled,
            PredictedCmd::BaseOrder(xy) => p.base_target = xy,
            PredictedCmd::Teleport { target_x, target_y } => {
                let cost = movement::teleport_cost(
                    &p.base,
                    p.base_origin.0,
                    p.base_origin.1,
                    target_x,
                    target_y,
                    balance,
                );
                let _ = p.economy.spend_energy(cost);
                p.teleport = TeleportState::Pending { target_x, target_y };
                p.base_target = None;
            }
        }
    }
    p
}

pub fn is_turret_weapon(weapon: WeaponType) -> bool {
    !matches!(weapon, WeaponType::Shooter)
}

fn push_capped<T>(buf: &mut Vec<T>, incoming: Vec<T>) {
    buf.extend(incoming);
    if buf.len() > MAX_PENDING_FX_EVENTS {
        let drop_count = buf.len() - MAX_PENDING_FX_EVENTS;
        buf.drain(0..drop_count);
    }
}

fn apply_my_base_snapshot(entry: &BaseSnapshot, base: &mut BaseGrid, balance: &BalanceConfig) {
    let buildings = entry
        .buildings
        .iter()
        .map(|b| {
            let state = match b.kind {
                BuildingKind::Barracks => ModuleState::Barracks {
                    drone: b.barracks_drone,
                    spawn_timer_sec: 0.0,
                },
                BuildingKind::Turret => ModuleState::Turret {
                    mode: b.turret_mode,
                    cooldown_sec: 0.0,
                },
                _ => ModuleState::Passive,
            };
            (
                b.slot,
                Building {
                    kind: b.kind,
                    level: b.level,
                    hp: b.hp,
                    max_hp: b.max_hp,
                    energy_invested: b.energy_invested,
                    essence_invested: b.essence_invested,
                    repair: b.repair.map(|r| RepairProgress {
                        remaining_hp: r.remaining_hp,
                        hp_per_sec: r.hp_per_sec,
                    }),
                    state,
                },
            )
        })
        .collect();
    let ruins = entry.ruins.iter().map(|r| (r.slot, r.remaining_sec)).collect();
    base.apply_snapshot(buildings, ruins, balance);
}

fn format_error_code(code: ErrorCode, seq: u32) -> String {
    let label = match code {
        ErrorCode::ProtocolMismatch => "ProtocolMismatch (обновите страницу)",
        ErrorCode::Unauthorized => "Unauthorized (требуется валидный join_token)",
        ErrorCode::RoomFull => "RoomFull (комната переполнена)",
        ErrorCode::InvalidSlot => "InvalidSlot",
        ErrorCode::NotEnoughResources => "NotEnoughResources",
    };
    if seq == 0 {
        format!("Action rejected: {label}")
    } else {
        format!("Action #{seq} rejected: {label}")
    }
}
