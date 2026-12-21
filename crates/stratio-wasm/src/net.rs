//! Сетевой мост браузерного WASM (`NetClient`): конечные автоматы `NetSession` и `TeleportState`,
//! единая очередь предикта (`PendingAction`), ограниченные буферы боевых событий и полный сброс `MatchData`.
//! Опирается на docs/network_and_meta.md §1 и docs/client_and_controls.md §1.

use std::collections::VecDeque;

use stratio_core::BalanceConfig;
use stratio_core::building::{self, BaseGrid, Building, ModuleState, RepairProgress};
use stratio_core::economy::EconomyState;
use stratio_core::grid::{AxialCoord, Rhombus};
use stratio_core::arena;
use stratio_core::types::{
    BuildingKind, DroneKind, OrderTarget, SlotId, StaticTargetRef, TurretMode,
};
use stratio_protocol::{
    AttractorSnapshot, BaseSnapshot, ClientMsg, CrystalSnapshot, DroneSnapshot, ErrorCode,
    HitscanShot, LeaderboardEntry, MeleeHit, NetBuildingKind, NetDroneKind, NetSlot, NetTurretMode,
    NetWeaponType, PROTOCOL_VERSION, RedFogMarker, RewardBurst, ServerMsg, ShieldSnapshot,
    TeleportSnapshot,
};

const MAX_QUEUE_LEN: usize = 64;
/// Потолок накопленных боевых событий при свёрнутой вкладке (защита от утечки памяти).
const MAX_PENDING_FX_EVENTS: usize = 128;
const TELEPORT_SNAP_JUMP_DIST: f32 = 120.0;
const TELEPORT_DONE_MIN_DIST: f32 = 40.0;

/// Конечный автомат сетевой сессии (команды разрешены только в `Active`).
pub enum NetSession {
    Disconnected,
    Joining,
    Active { player_id: u32, centered_once: bool },
    GameOver(String),
}

/// Конечный автомат Гиперпрыжка на клиенте (для отзывчивости при пинге `200+` мс).
#[derive(Clone, Copy, Default)]
pub enum TeleportState {
    #[default]
    Idle,
    Pending { seq: u32, target_x: f32, target_y: f32 },
    Charging { target_x: f32, target_y: f32, remaining_sec: f32 },
}

/// Локально предсказываемое действие над своей базой (подтверждается по `last_ack_seq`).
#[derive(Clone, Copy)]
pub enum PendingAction {
    Build(SlotId, BuildingKind),
    Upgrade(SlotId),
    Repair(SlotId),
    Sell(SlotId),
    SetBarracksMode(SlotId, DroneKind),
    SetTurretMode(SlotId, TurretMode),
}

/// Результат разбора входящего пакета сервера.
#[derive(Default)]
pub struct PacketOutcome {
    pub changed: bool,
    pub recenter_camera: bool,
    pub base_jumped: bool,
    pub squad_update: Option<(bool, Option<(f32, f32)>)>,
}

/// Все данные текущего матча (сбрасываются целиком при переподключении/разрыве).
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
    pub teleport: TeleportState,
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

#[derive(Clone, Copy)]
struct PendingCmd {
    seq: u32,
    action: PendingAction,
}

#[derive(Clone, Copy)]
struct PendingSquad {
    seq: u32,
    target: Option<(f32, f32)>,
}

pub struct NetClient {
    pub session: NetSession,
    pub data: MatchData,
    pub my_nickname: String,
    pub rtt_ms: Option<u32>,
    pub last_error: Option<String>,
    default_zone_radius: f32,
    next_seq: u32,
    pending_cmds: VecDeque<PendingCmd>,
    pending_squad: Option<PendingSquad>,
    pending_auto_reinforce: Option<(u32, bool)>,
    outbox: VecDeque<Vec<u8>>,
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
            last_error: None,
            default_zone_radius,
            next_seq: 1,
            pending_cmds: VecDeque::new(),
            pending_squad: None,
            pending_auto_reinforce: None,
            outbox: VecDeque::new(),
        }
    }

    pub fn start_online(&mut self, nickname: &str, join_token: &str) {
        self.reset_state(NetSession::Joining);
        self.my_nickname = nickname.to_string();
        self.push_raw(&ClientMsg::Join {
            protocol_version: PROTOCOL_VERSION,
            join_token: join_token.to_string(),
        });
    }

    pub fn on_disconnect(&mut self) {
        // Сервер закрывает WS сразу после `GameOver` — сохраняем экран итогов матча.
        let next = match std::mem::replace(&mut self.session, NetSession::Disconnected) {
            NetSession::GameOver(text) => NetSession::GameOver(text),
            _ => NetSession::Disconnected,
        };
        self.reset_state(next);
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

    pub fn is_teleport_busy(&self) -> bool {
        !matches!(self.data.teleport, TeleportState::Idle)
    }

    pub fn take_outgoing(&mut self) -> Option<Vec<u8>> {
        self.outbox.pop_front()
    }

    pub fn build_ping(now_ms: u32) -> Vec<u8> {
        stratio_protocol::encode_client(&ClientMsg::Ping { client_ts_ms: now_ms }).unwrap_or_default()
    }

    pub fn queue_predicted(&mut self, action: PendingAction) {
        if !self.is_active() {
            return;
        }
        let seq = self.alloc_seq();
        if self.pending_cmds.len() >= MAX_QUEUE_LEN {
            self.pending_cmds.pop_front();
        }
        self.pending_cmds.push_back(PendingCmd { seq, action });

        let msg = match action {
            PendingAction::Build(slot, kind) => ClientMsg::Build {
                seq,
                slot: encode_slot(slot),
                kind: encode_building_kind(kind),
            },
            PendingAction::Upgrade(slot) => ClientMsg::Upgrade { seq, slot: encode_slot(slot) },
            PendingAction::Repair(slot) => ClientMsg::Repair { seq, slot: encode_slot(slot) },
            PendingAction::Sell(slot) => ClientMsg::Sell { seq, slot: encode_slot(slot) },
            PendingAction::SetBarracksMode(slot, dk) => ClientMsg::SetBarracksMode {
                seq,
                slot: encode_slot(slot),
                drone_kind: encode_drone_kind(dk),
            },
            PendingAction::SetTurretMode(slot, mode) => ClientMsg::SetTurretMode {
                seq,
                slot: encode_slot(slot),
                mode: encode_turret_mode(mode),
            },
        };
        self.push_raw(&msg);
    }

    pub fn send(&mut self, msg: &ClientMsg) {
        if self.is_active() {
            self.push_raw(msg);
        }
    }

    pub fn send_squad_order(&mut self, target: Option<(f32, f32)>, cmd: SquadCmd) {
        if !self.is_active() {
            return;
        }
        let seq = self.alloc_seq();
        self.pending_squad = Some(PendingSquad { seq, target });
        let msg = match cmd {
            SquadCmd::Order(target) => ClientMsg::SquadOrder {
                seq,
                target: encode_order_target(target),
            },
            SquadCmd::RecallHome => ClientMsg::SquadRecallHome { seq },
        };
        self.push_raw(&msg);
    }

    pub fn send_auto_reinforce(&mut self, enabled: bool) {
        if !self.is_active() {
            return;
        }
        let seq = self.alloc_seq();
        self.pending_auto_reinforce = Some((seq, enabled));
        self.push_raw(&ClientMsg::SquadSetAutoReinforce { seq, enabled });
    }

    pub fn send_base_teleport(&mut self, x: f32, y: f32) {
        if !self.is_active() || self.is_teleport_busy() {
            return;
        }
        let seq = self.alloc_seq();
        self.data.teleport = TeleportState::Pending { seq, target_x: x, target_y: y };
        self.push_raw(&ClientMsg::BaseTeleport { seq, x, y });
    }

    pub fn on_server_packet(
        &mut self,
        bytes: &[u8],
        now_ms: u32,
        base: &mut BaseGrid,
        economy: &mut EconomyState,
        base_origin: &mut (f32, f32),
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
            ServerMsg::Pong { client_ts_ms, server_tps, .. } => {
                self.rtt_ms = Some(now_ms.saturating_sub(client_ts_ms));
                self.data.server_tps = server_tps;
                PacketOutcome::default()
            }
            ServerMsg::MatchLeaderboard { entries } => {
                self.data.leaderboard = entries;
                PacketOutcome::default()
            }
            ServerMsg::GameOver { score, survival_sec, kills, buildings_destroyed, killer_name } => {
                let killer = killer_name.as_deref().unwrap_or("Арена");
                self.session = NetSession::GameOver(format!(
                    "Ядро уничтожено ({killer})\nОчки: {score} | Убийств: {kills} | Модулей: {buildings_destroyed} | Время: {survival_sec} с"
                ));
                PacketOutcome { changed: true, ..PacketOutcome::default() }
            }
            ServerMsg::ActionError { seq, code } => {
                if seq > 0 {
                    self.pending_cmds.retain(|cmd| cmd.seq != seq);
                    if matches!(self.data.teleport, TeleportState::Pending { seq: s, .. } if s == seq) {
                        self.data.teleport = TeleportState::Idle;
                    }
                    if self.pending_squad.is_some_and(|p| p.seq == seq) {
                        self.pending_squad = None;
                    }
                    if self.pending_auto_reinforce.is_some_and(|(s, _)| s == seq) {
                        self.pending_auto_reinforce = None;
                    }
                }
                self.last_error = Some(format_error_code(code, seq));
                PacketOutcome::default()
            }
            ServerMsg::Snapshot(snap) => {
                *economy = EconomyState::from_values(snap.energy, snap.essence);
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

                let resolved_squad_target = match self.pending_squad {
                    Some(p) if snap.last_ack_seq < p.seq => p.target,
                    _ => {
                        self.pending_squad = None;
                        snap.squad_target
                    }
                };
                let resolved_auto_reinforce = match self.pending_auto_reinforce {
                    Some((seq, enabled)) if snap.last_ack_seq < seq => enabled,
                    _ => {
                        self.pending_auto_reinforce = None;
                        snap.auto_reinforce
                    }
                };

                let my_id = self.my_player_id();
                let mut applied_mine = false;
                let mut out = PacketOutcome {
                    changed: true,
                    squad_update: Some((resolved_auto_reinforce, resolved_squad_target)),
                    ..PacketOutcome::default()
                };

                for entry in snap.bases {
                    if Some(entry.player_id) == my_id {
                        let prev_origin = *base_origin;
                        let prev_tp_busy = self.is_teleport_busy();
                        *base_origin = (entry.x, entry.y);
                        self.data.my_shield = entry.shield;
                        self.data.my_zone_radius = entry.zone_radius;
                        self.data.teleport =
                            reconcile_teleport(self.data.teleport, entry.teleport, snap.last_ack_seq);

                        let curr_tp_busy = self.is_teleport_busy();
                        let dist = (entry.x - prev_origin.0).hypot(entry.y - prev_origin.1);
                        if let NetSession::Active { centered_once, .. } = &mut self.session {
                            out.recenter_camera = !*centered_once;
                            let tp_done = prev_tp_busy && !curr_tp_busy && dist > TELEPORT_DONE_MIN_DIST;
                            out.base_jumped =
                                *centered_once && (tp_done || dist > TELEPORT_SNAP_JUMP_DIST);
                            *centered_once = true;
                        }
                        apply_my_base_snapshot(&entry, base, balance);
                        applied_mine = true;
                    } else {
                        self.data.other_bases.push(entry);
                    }
                }

                self.pending_cmds.retain(|cmd| cmd.seq > snap.last_ack_seq);
                if applied_mine {
                    self.replay_pending(base, economy, balance);
                }
                out
            }
        }
    }

    fn reset_state(&mut self, next_session: NetSession) {
        self.session = next_session;
        self.data = MatchData { my_zone_radius: self.default_zone_radius, ..MatchData::default() };
        self.rtt_ms = None;
        self.last_error = None;
        self.pending_cmds.clear();
        self.pending_squad = None;
        self.pending_auto_reinforce = None;
        self.outbox.clear();
    }

    fn replay_pending(&self, base: &mut BaseGrid, economy: &mut EconomyState, balance: &BalanceConfig) {
        for cmd in &self.pending_cmds {
            match cmd.action {
                PendingAction::Build(s, k) => { let _ = building::build(base, economy, s, k, balance); }
                PendingAction::Upgrade(s) => { let _ = building::upgrade(base, economy, s, balance); }
                PendingAction::Repair(s) => { let _ = building::start_repair(base, economy, s, balance); }
                PendingAction::Sell(s) => { let _ = building::sell(base, economy, s, balance); }
                PendingAction::SetBarracksMode(s, d) => {
                    let _ = building::set_barracks_mode(base, s, d, balance);
                }
                PendingAction::SetTurretMode(s, m) => {
                    let _ = building::set_turret_mode(base, s, m, balance);
                }
            }
        }
    }

    fn alloc_seq(&mut self) -> u32 {
        let seq = self.next_seq;
        self.next_seq = self.next_seq.wrapping_add(1);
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

pub fn decode_slot(slot: NetSlot) -> Option<SlotId> {
    match slot {
        NetSlot::Full { q, r } => Some(SlotId::Full(AxialCoord { q, r })),
        NetSlot::Rhombus { q, r, sector } => {
            Rhombus::from_index(sector).map(|rh| SlotId::Rhombus(AxialCoord { q, r }, rh))
        }
    }
}

pub fn encode_slot(slot: SlotId) -> NetSlot {
    match slot {
        SlotId::Full(c) => NetSlot::Full { q: c.q, r: c.r },
        SlotId::Rhombus(c, r) => NetSlot::Rhombus { q: c.q, r: c.r, sector: r as u8 },
    }
}

pub fn decode_building_kind(kind: NetBuildingKind) -> BuildingKind {
    BuildingKind::from_u8(kind as u8).unwrap_or(BuildingKind::Hq)
}

pub fn decode_drone_kind(kind: NetDroneKind) -> DroneKind {
    DroneKind::from_u8(kind as u8).unwrap_or(DroneKind::Raider)
}

pub fn decode_turret_mode(mode: NetTurretMode) -> TurretMode {
    TurretMode::from_u8(mode as u8).unwrap_or(TurretMode::Autocannon)
}

pub fn is_turret_weapon(weapon: NetWeaponType) -> bool {
    !matches!(weapon, NetWeaponType::Shooter)
}

fn encode_building_kind(kind: BuildingKind) -> NetBuildingKind {
    NetBuildingKind::from_u8(kind.to_u8()).unwrap_or(NetBuildingKind::Hq)
}

fn encode_drone_kind(kind: DroneKind) -> NetDroneKind {
    NetDroneKind::from_u8(kind.to_u8()).unwrap_or(NetDroneKind::Raider)
}

fn encode_turret_mode(mode: TurretMode) -> NetTurretMode {
    NetTurretMode::from_u8(mode.to_u8()).unwrap_or(NetTurretMode::Autocannon)
}

fn push_capped<T>(buf: &mut Vec<T>, incoming: Vec<T>) {
    buf.extend(incoming);
    if buf.len() > MAX_PENDING_FX_EVENTS {
        let drop_count = buf.len() - MAX_PENDING_FX_EVENTS;
        buf.drain(0..drop_count);
    }
}

fn reconcile_teleport(cur: TeleportState, srv: Option<TeleportSnapshot>, ack: u32) -> TeleportState {
    if let Some(tp) = srv
        && let Some((target_x, target_y)) = tp.target
    {
        return TeleportState::Charging {
            target_x,
            target_y,
            remaining_sec: tp.remaining_sec,
        };
    }
    match cur {
        TeleportState::Pending { seq, .. } if ack < seq => cur,
        _ => TeleportState::Idle,
    }
}

fn apply_my_base_snapshot(entry: &BaseSnapshot, base: &mut BaseGrid, balance: &BalanceConfig) {
    let buildings = entry
        .buildings
        .iter()
        .filter_map(|b| {
            let slot = decode_slot(b.slot)?;
            let kind = decode_building_kind(b.kind);
            let state = match kind {
                BuildingKind::Barracks => ModuleState::Barracks {
                    drone: decode_drone_kind(b.barracks_drone),
                    spawn_timer_sec: 0.0,
                },
                BuildingKind::Turret => ModuleState::Turret {
                    mode: decode_turret_mode(b.turret_mode),
                    cooldown_sec: 0.0,
                },
                _ => ModuleState::Passive,
            };
            Some((
                slot,
                Building {
                    kind,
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
            ))
        })
        .collect();
    let ruins = entry
        .ruins
        .iter()
        .filter_map(|r| Some((decode_slot(r.slot)?, r.remaining_sec)))
        .collect();
    base.apply_snapshot(buildings, ruins, balance);
}

pub(crate) fn encode_order_target(target: OrderTarget) -> stratio_protocol::NetOrderTarget {
    match target {
        OrderTarget::Point { x, y } => stratio_protocol::NetOrderTarget::Point { x, y },
        OrderTarget::Focus(StaticTargetRef::Building(ts)) => {
            stratio_protocol::NetOrderTarget::Focus(stratio_protocol::NetStaticTargetRef::Building {
                target_player_id: ts.owner_id,
                slot: encode_slot(ts.slot),
            })
        }
        OrderTarget::Focus(StaticTargetRef::Attractor(id)) => {
            stratio_protocol::NetOrderTarget::Focus(stratio_protocol::NetStaticTargetRef::Attractor(id))
        }
        OrderTarget::Focus(StaticTargetRef::Crystal(id)) => {
            stratio_protocol::NetOrderTarget::Focus(stratio_protocol::NetStaticTargetRef::Crystal(id))
        }
    }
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
