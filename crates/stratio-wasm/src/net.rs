//! Сетевой мост браузерного WASM: кодирование `ClientMsg`, декодирование `ServerMsg`,
//! честный предикт стройки (`pending_cmds` + `last_ack_seq`) и предикт зарядки телепорта (`pending_tp`).
//! Опирается на docs/network_and_meta.md §1 и docs/client_and_controls.md §1.

use std::collections::VecDeque;

use stratio_core::BalanceConfig;
use stratio_core::building::{self, BaseGrid, Building, BuildingKind, RepairProgress, SlotId};
use stratio_core::drone::{DroneKind, SquadTarget};
use stratio_core::economy::EconomyState;
use stratio_core::grid::{AxialCoord, Rhombus};
use stratio_protocol::{
    AttractorSnapshot, BaseSnapshot, ClientMsg, DroneSnapshot, ErrorCode, HitscanShot,
    IntruderPing, LeaderboardEntry, MeleeHit, NetBuildingKind, NetDroneKind, NetSlot,
    PROTOCOL_VERSION, RedFogMarker, ServerMsg, TopLeaderMarker,
};

use crate::camera::Camera;

const MAX_PENDING_CMDS: usize = 64;
const MAX_OUTBOX_PACKETS: usize = 64;

#[derive(Clone, Copy)]
enum PendingAction {
    Build(SlotId, BuildingKind),
    Upgrade(SlotId),
    Repair(SlotId),
    Sell(SlotId),
    SetBarracksMode(SlotId, bool, DroneKind),
    SetTurretMode(SlotId, u8),
}

#[derive(Clone, Copy)]
struct PendingCmd {
    seq: u32,
    action: PendingAction,
}

/// Итоговая статистика поражения при получении `ServerMsg::GameOver`.
#[derive(Clone)]
pub struct GameOverState {
    pub score: u32,
    pub survival_sec: u32,
    pub kills: u32,
    pub buildings_destroyed: u32,
    pub reason: String,
}

/// Сетевое состояние клиента (всегда работает поверх `stratio-game`, без оффлайн-песочницы).
pub struct NetClient {
    connected: bool,
    my_player_id: Option<u32>,
    centered_once: bool,
    next_seq: u32,
    rtt_ms: Option<u32>,
    last_error: Option<String>,
    score: u32,
    under_attack: bool,
    my_has_shield: bool,
    my_zone_radius: f32,
    /// Подтверждённая сервером зарядка телепорта: `(target_x, target_y, remaining_sec)`.
    my_teleport: Option<(f32, f32, f32)>,
    /// Клиентский предикт старта зарядки телепорта `pendingTp` до первого ответа сервера.
    pending_tp: Option<(f32, f32)>,
    other_bases: Vec<BaseSnapshot>,
    drones: Vec<DroneSnapshot>,
    attractors: Vec<AttractorSnapshot>,
    hitscan_shots: Vec<HitscanShot>,
    melee_hits: Vec<MeleeHit>,
    top_leaders: Vec<TopLeaderMarker>,
    intruder_pings: Vec<IntruderPing>,
    red_fog: Vec<RedFogMarker>,
    leaderboard: Vec<LeaderboardEntry>,
    game_over: Option<GameOverState>,
    pending_cmds: VecDeque<PendingCmd>,
    outbox: VecDeque<Vec<u8>>,
}

impl NetClient {
    pub fn new(balance: &BalanceConfig) -> Self {
        Self {
            connected: false,
            my_player_id: None,
            centered_once: false,
            next_seq: 1,
            rtt_ms: None,
            last_error: None,
            score: 0,
            under_attack: false,
            my_has_shield: false,
            my_zone_radius: balance.world.zone_base_radius,
            my_teleport: None,
            pending_tp: None,
            other_bases: Vec::new(),
            drones: Vec::new(),
            attractors: Vec::new(),
            hitscan_shots: Vec::new(),
            melee_hits: Vec::new(),
            top_leaders: Vec::new(),
            intruder_pings: Vec::new(),
            red_fog: Vec::new(),
            leaderboard: Vec::new(),
            game_over: None,
            pending_cmds: VecDeque::new(),
            outbox: VecDeque::new(),
        }
    }

    /// Ставит в очередь первый пакет `ClientMsg::Join` после открытия WebSocket.
    pub fn start_online(&mut self, nickname: &str) {
        self.connected = true;
        self.my_player_id = None;
        self.centered_once = false;
        self.rtt_ms = None;
        self.last_error = None;
        self.score = 0;
        self.under_attack = false;
        self.my_has_shield = false;
        self.my_teleport = None;
        self.pending_tp = None;
        self.game_over = None;
        self.other_bases.clear();
        self.drones.clear();
        self.attractors.clear();
        self.hitscan_shots.clear();
        self.melee_hits.clear();
        self.top_leaders.clear();
        self.intruder_pings.clear();
        self.red_fog.clear();
        self.leaderboard.clear();
        self.pending_cmds.clear();
        self.outbox.clear();

        self.push_msg(&ClientMsg::Join {
            protocol_version: PROTOCOL_VERSION,
            join_token: nickname.to_string(),
        });
    }

    pub fn on_disconnect(&mut self) {
        self.connected = false;
        self.my_player_id = None;
        self.centered_once = false;
        self.rtt_ms = None;
        self.my_teleport = None;
        self.pending_tp = None;
        self.other_bases.clear();
        self.drones.clear();
        self.pending_cmds.clear();
        self.outbox.clear();
    }

    pub fn is_connected(&self) -> bool {
        self.connected && self.my_player_id.is_some()
    }

    pub fn rtt_ms(&self) -> i32 {
        self.rtt_ms.map_or(-1, |ms| ms as i32)
    }

    pub fn score(&self) -> u32 {
        self.score
    }

    pub fn under_attack(&self) -> bool {
        self.under_attack
    }

    pub fn my_has_shield(&self) -> bool {
        self.my_has_shield
    }

    pub fn my_zone_radius(&self) -> f32 {
        self.my_zone_radius
    }

    pub fn my_teleport(&self) -> Option<(f32, f32, f32)> {
        self.my_teleport
    }

    pub fn pending_tp(&self) -> Option<(f32, f32)> {
        self.pending_tp
    }

    pub fn take_last_error(&mut self) -> Option<String> {
        self.last_error.take()
    }

    pub fn my_player_id(&self) -> Option<u32> {
        self.my_player_id
    }

    pub fn other_bases(&self) -> &[BaseSnapshot] {
        &self.other_bases
    }

    pub fn drones(&self) -> &[DroneSnapshot] {
        &self.drones
    }

    pub fn top_leaders(&self) -> &[TopLeaderMarker] {
        &self.top_leaders
    }

    pub fn intruder_pings(&self) -> &[IntruderPing] {
        &self.intruder_pings
    }

    pub fn red_fog(&self) -> &[RedFogMarker] {
        &self.red_fog
    }

    pub fn attractors(&self) -> &[AttractorSnapshot] {
        &self.attractors
    }

    pub fn leaderboard(&self) -> &[LeaderboardEntry] {
        &self.leaderboard
    }

    pub fn game_over(&self) -> Option<&GameOverState> {
        self.game_over.as_ref()
    }

    pub fn take_hitscan_shots(&mut self) -> Vec<HitscanShot> {
        std::mem::take(&mut self.hitscan_shots)
    }

    pub fn take_melee_hits(&mut self) -> Vec<MeleeHit> {
        std::mem::take(&mut self.melee_hits)
    }

    pub fn take_outgoing(&mut self) -> Option<Vec<u8>> {
        self.outbox.pop_front()
    }

    pub fn build_ping(now_ms: u32) -> Vec<u8> {
        stratio_protocol::encode_client(&ClientMsg::Ping {
            client_ts_ms: now_ms,
        })
        .unwrap_or_default()
    }

    pub fn queue_build(&mut self, slot: SlotId, kind: BuildingKind) {
        if !self.connected {
            return;
        }
        let seq = self.alloc_seq();
        self.push_pending(seq, PendingAction::Build(slot, kind));
        self.push_msg(&ClientMsg::Build {
            seq,
            slot: encode_slot(slot),
            kind: encode_kind(kind),
        });
    }

    pub fn queue_upgrade(&mut self, slot: SlotId) {
        if !self.connected {
            return;
        }
        let seq = self.alloc_seq();
        self.push_pending(seq, PendingAction::Upgrade(slot));
        self.push_msg(&ClientMsg::Upgrade {
            seq,
            slot: encode_slot(slot),
        });
    }

    pub fn queue_repair(&mut self, slot: SlotId) {
        if !self.connected {
            return;
        }
        let seq = self.alloc_seq();
        self.push_pending(seq, PendingAction::Repair(slot));
        self.push_msg(&ClientMsg::Repair {
            seq,
            slot: encode_slot(slot),
        });
    }

    pub fn queue_sell(&mut self, slot: SlotId) {
        if !self.connected {
            return;
        }
        let seq = self.alloc_seq();
        self.push_pending(seq, PendingAction::Sell(slot));
        self.push_msg(&ClientMsg::Sell {
            seq,
            slot: encode_slot(slot),
        });
    }

    pub fn queue_barracks_mode(&mut self, slot: SlotId, paused: bool, drone_kind: DroneKind) {
        if !self.connected {
            return;
        }
        let seq = self.alloc_seq();
        self.push_pending(seq, PendingAction::SetBarracksMode(slot, paused, drone_kind));
        self.push_msg(&ClientMsg::SetBarracksMode {
            seq,
            slot: encode_slot(slot),
            paused,
            drone_kind: encode_drone_kind(drone_kind),
        });
    }

    pub fn queue_turret_mode(&mut self, slot: SlotId, mode: u8) {
        if !self.connected {
            return;
        }
        let seq = self.alloc_seq();
        self.push_pending(seq, PendingAction::SetTurretMode(slot, mode));
        self.push_msg(&ClientMsg::SetTurretMode {
            seq,
            slot: encode_slot(slot),
            mode,
        });
    }

    pub fn send_squad_order_point(&mut self, x: f32, y: f32) {
        if self.connected {
            self.push_msg(&ClientMsg::SquadOrderPoint { x, y });
        }
    }

    pub fn send_squad_order_entity(&mut self, target_player_id: u32, slot: SlotId) {
        if self.connected {
            self.push_msg(&ClientMsg::SquadOrderEntity {
                target_player_id,
                slot: encode_slot(slot),
            });
        }
    }

    pub fn send_auto_reinforce(&mut self, enabled: bool) {
        if self.connected {
            self.push_msg(&ClientMsg::SquadSetAutoReinforce { enabled });
        }
    }

    pub fn send_recall_home(&mut self) {
        if self.connected {
            self.push_msg(&ClientMsg::SquadRecallHome);
        }
    }

    pub fn send_base_move(&mut self, x: f32, y: f32) {
        if self.connected {
            self.push_msg(&ClientMsg::BaseMove { x, y });
        }
    }

    pub fn send_base_teleport(&mut self, x: f32, y: f32) {
        if self.connected {
            self.pending_tp = Some((x, y));
            self.push_msg(&ClientMsg::BaseTeleport { x, y });
        }
    }

    pub fn send_set_focus(&mut self, target_player_id: u32, slot: SlotId) {
        if self.connected {
            self.push_msg(&ClientMsg::SetFocus {
                target_player_id,
                slot: encode_slot(slot),
            });
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn on_server_packet(
        &mut self,
        bytes: &[u8],
        now_ms: u32,
        base: &mut BaseGrid,
        economy: &mut EconomyState,
        base_origin: &mut (f32, f32),
        auto_reinforce: &mut bool,
        squad_target: &mut SquadTarget,
        camera: &mut Camera,
        balance: &BalanceConfig,
    ) -> bool {
        let Ok(msg) = stratio_protocol::decode_server(bytes) else {
            return false;
        };

        match msg {
            ServerMsg::Welcome { player_id, .. } => {
                self.my_player_id = Some(player_id);
                false
            }
            ServerMsg::Pong { client_ts_ms, .. } => {
                self.rtt_ms = Some(now_ms.saturating_sub(client_ts_ms));
                false
            }
            ServerMsg::MatchLeaderboard { entries } => {
                self.leaderboard = entries;
                false
            }
            ServerMsg::GameOver {
                score,
                survival_sec,
                kills,
                buildings_destroyed,
                reason,
            } => {
                self.game_over = Some(GameOverState {
                    score,
                    survival_sec,
                    kills,
                    buildings_destroyed,
                    reason,
                });
                true
            }
            ServerMsg::ActionError { seq, code } => {
                if seq > 0 {
                    self.pending_cmds.retain(|cmd| cmd.seq != seq);
                } else {
                    self.pending_tp = None;
                }
                self.last_error = Some(format_error_code(code, seq));
                false
            }
            ServerMsg::Snapshot(snap) => {
                economy.energy = snap.energy;
                economy.essence = snap.essence;
                self.score = snap.score;
                self.under_attack = snap.under_attack;
                *auto_reinforce = snap.auto_reinforce;
                *squad_target = match snap.squad_target {
                    Some((x, y)) => SquadTarget::Point { x, y },
                    None => SquadTarget::None,
                };
                self.drones = snap.drones;
                self.attractors = snap.attractors;
                self.hitscan_shots.extend(snap.hitscan_shots);
                self.melee_hits.extend(snap.melee_hits);
                self.top_leaders = snap.top_leaders;
                self.intruder_pings = snap.intruder_pings;
                self.red_fog = snap.red_fog;
                self.other_bases.clear();

                let mut applied_mine = false;
                for entry in snap.bases {
                    if Some(entry.player_id) == self.my_player_id {
                        let prev_origin = *base_origin;
                        *base_origin = (entry.x, entry.y);
                        self.my_has_shield = entry.has_shield;
                        self.my_zone_radius = entry.zone_radius;
                        self.my_teleport = entry
                            .teleport_target
                            .map(|(tx, ty)| (tx, ty, entry.teleport_remaining_sec));
                        if self.my_teleport.is_some() {
                            self.pending_tp = None;
                        }

                        let recenter = !self.centered_once;
                        let jumped =
                            self.centered_once && (entry.x - prev_origin.0).hypot(entry.y - prev_origin.1) > 40.0;
                        self.centered_once = true;
                        camera.set_base_origin(entry.x, entry.y, recenter);
                        if jumped {
                            self.pending_tp = None;
                            camera.start_follow_transfer();
                        }

                        let buildings = entry
                            .buildings
                            .iter()
                            .filter_map(|b| {
                                let slot = decode_slot(b.slot)?;
                                Some((
                                    slot,
                                    Building {
                                        kind: decode_kind(b.kind),
                                        level: b.level,
                                        hp: b.hp,
                                        max_hp: b.max_hp,
                                        energy_invested: b.energy_invested,
                                        essence_invested: b.essence_invested,
                                        repair: b.repair.map(|r| RepairProgress {
                                            remaining_hp: r.remaining_hp,
                                            hp_per_sec: r.hp_per_sec,
                                        }),
                                        barracks_paused: b.barracks_paused,
                                        barracks_drone: decode_drone_kind(b.barracks_drone),
                                        spawn_timer_sec: 0.0,
                                        turret_mode: b.turret_mode,
                                        attack_cooldown_sec: 0.0,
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
                        applied_mine = true;
                    } else {
                        self.other_bases.push(entry);
                    }
                }

                self.pending_cmds.retain(|cmd| cmd.seq > snap.last_ack_seq);
                if applied_mine {
                    self.replay_pending(base, economy, balance);
                }
                true
            }
        }
    }

    fn replay_pending(
        &self,
        base: &mut BaseGrid,
        economy: &mut EconomyState,
        balance: &BalanceConfig,
    ) {
        for cmd in &self.pending_cmds {
            match cmd.action {
                PendingAction::Build(slot, kind) => {
                    building::build(base, economy, slot, kind, balance);
                }
                PendingAction::Upgrade(slot) => {
                    building::upgrade(base, economy, slot, balance);
                }
                PendingAction::Repair(slot) => {
                    building::start_repair(base, economy, slot, balance);
                }
                PendingAction::Sell(slot) => {
                    building::sell(base, economy, slot, balance);
                }
                PendingAction::SetBarracksMode(slot, paused, kind) => {
                    building::set_barracks_mode(base, slot, paused, kind, balance);
                }
                PendingAction::SetTurretMode(slot, mode) => {
                    building::set_turret_mode(base, slot, mode, balance);
                }
            }
        }
    }

    fn alloc_seq(&mut self) -> u32 {
        let seq = self.next_seq;
        self.next_seq = self.next_seq.wrapping_add(1);
        seq
    }

    fn push_pending(&mut self, seq: u32, action: PendingAction) {
        if self.pending_cmds.len() >= MAX_PENDING_CMDS {
            self.pending_cmds.pop_front();
        }
        self.pending_cmds.push_back(PendingCmd { seq, action });
    }

    fn push_msg(&mut self, msg: &ClientMsg) {
        if let Ok(bytes) = stratio_protocol::encode_client(msg) {
            if self.outbox.len() >= MAX_OUTBOX_PACKETS {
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

pub fn decode_kind(kind: NetBuildingKind) -> BuildingKind {
    match kind {
        NetBuildingKind::Hq => BuildingKind::Hq,
        NetBuildingKind::Generator => BuildingKind::Generator,
        NetBuildingKind::Turret => BuildingKind::Turret,
        NetBuildingKind::Barracks => BuildingKind::Barracks,
        NetBuildingKind::Node => BuildingKind::Node,
        NetBuildingKind::Engine => BuildingKind::Engine,
    }
}

pub fn decode_drone_kind(kind: NetDroneKind) -> DroneKind {
    match kind {
        NetDroneKind::Raider => DroneKind::Raider,
        NetDroneKind::Shooter => DroneKind::Shooter,
        NetDroneKind::Titan => DroneKind::Titan,
    }
}

fn encode_slot(slot: SlotId) -> NetSlot {
    match slot {
        SlotId::Full(c) => NetSlot::Full { q: c.q, r: c.r },
        SlotId::Rhombus(c, r) => NetSlot::Rhombus {
            q: c.q,
            r: c.r,
            sector: r as u8,
        },
    }
}

fn encode_kind(kind: BuildingKind) -> NetBuildingKind {
    match kind {
        BuildingKind::Hq => NetBuildingKind::Hq,
        BuildingKind::Generator => NetBuildingKind::Generator,
        BuildingKind::Turret => NetBuildingKind::Turret,
        BuildingKind::Barracks => NetBuildingKind::Barracks,
        BuildingKind::Node => NetBuildingKind::Node,
        BuildingKind::Engine => NetBuildingKind::Engine,
    }
}

fn encode_drone_kind(kind: DroneKind) -> NetDroneKind {
    match kind {
        DroneKind::Raider => NetDroneKind::Raider,
        DroneKind::Shooter => NetDroneKind::Shooter,
        DroneKind::Titan => NetDroneKind::Titan,
    }
}

fn format_error_code(code: ErrorCode, seq: u32) -> String {
    let label = match code {
        ErrorCode::ProtocolMismatch => "ProtocolMismatch (обновите страницу)",
        ErrorCode::Unauthorized => "Unauthorized (требуется DEV_BYPASS_AUTH=1)",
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
