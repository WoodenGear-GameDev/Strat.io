//! Сетевой мост браузерного WASM: кодирование `ClientMsg`, декодирование `ServerMsg`,
//! честный предикт стройки (`pending_cmds` + `last_ack_seq`) и хранение баз других игроков.
//! Опирается на docs/network_and_meta.md §1 и docs/client_and_controls.md §1.

use std::collections::VecDeque;

use stratio_core::BalanceConfig;
use stratio_core::building::{self, BaseGrid, Building, BuildingKind, RepairProgress, SlotId};
use stratio_core::drone::{DroneKind, SquadTarget};
use stratio_core::economy::EconomyState;
use stratio_core::grid::{AxialCoord, Rhombus};
use stratio_protocol::{
    BaseSnapshot, ClientMsg, DroneSnapshot, ErrorCode, NetBuildingKind, NetDroneKind, NetSlot,
    PROTOCOL_VERSION, ServerMsg,
};

use crate::camera::Camera;

/// Жёсткий верхний предел буфера неподтверждённых команд предикта (docs/client_and_controls.md §1),
/// чтобы свайп при потере связи не раздувал память.
const MAX_PENDING_CMDS: usize = 64;
/// Верхний предел очереди исходящих пакетов `outbox`.
const MAX_OUTBOX_PACKETS: usize = 64;

/// Тип локально предсказанной команды, ожидающей подтверждения сервером.
#[derive(Clone, Copy)]
enum PendingAction {
    Build(SlotId, BuildingKind),
    Upgrade(SlotId),
    Repair(SlotId),
    Sell(SlotId),
    SetBarracksMode(SlotId, bool, DroneKind),
}

/// Одна неподтверждённая команда в очереди предикта.
#[derive(Clone, Copy)]
struct PendingCmd {
    seq: u32,
    action: PendingAction,
}

/// Сетевое состояние клиента (активно только при подключении по WebSocket `?dev=1`).
pub struct NetClient {
    online: bool,
    my_player_id: Option<u32>,
    centered_once: bool,
    next_seq: u32,
    rtt_ms: Option<u32>,
    last_error: Option<String>,
    /// Снимки баз всех остальных игроков в комнате (для отрисовки на арене).
    other_bases: Vec<BaseSnapshot>,
    /// Снимки всех живых дронов комнаты из последнего `WorldSnapshot`.
    drones: Vec<DroneSnapshot>,
    /// Ограниченная очередь неподтверждённых команд для повторного наката поверх `Snapshot`.
    pending_cmds: VecDeque<PendingCmd>,
    /// Ограниченная очередь готовых бинарных пакетов `postcard` для отправки в WebSocket (`O(1)` pop_front).
    outbox: VecDeque<Vec<u8>>,
}

impl NetClient {
    /// Создаёт оффлайн-состояние (локальная песочница без WebSocket).
    pub fn new() -> Self {
        Self {
            online: false,
            my_player_id: None,
            centered_once: false,
            next_seq: 1,
            rtt_ms: None,
            last_error: None,
            other_bases: Vec::new(),
            drones: Vec::new(),
            pending_cmds: VecDeque::new(),
            outbox: VecDeque::new(),
        }
    }

    /// Переключает клиент в онлайн-режим и ставит в очередь первый пакет `ClientMsg::Join`.
    pub fn start_online(&mut self, nickname: &str) {
        self.online = true;
        self.my_player_id = None;
        self.centered_once = false;
        self.rtt_ms = None;
        self.last_error = None;
        self.other_bases.clear();
        self.drones.clear();
        self.pending_cmds.clear();
        self.outbox.clear();

        self.push_msg(&ClientMsg::Join {
            protocol_version: PROTOCOL_VERSION,
            join_token: nickname.to_string(),
        });
    }

    /// Сбрасывает сетевое состояние при закрытии WebSocket, очищая `outbox` и `pending_cmds`.
    pub fn on_disconnect(&mut self) {
        self.online = false;
        self.my_player_id = None;
        self.centered_once = false;
        self.rtt_ms = None;
        self.other_bases.clear();
        self.drones.clear();
        self.pending_cmds.clear();
        self.outbox.clear();
    }

    /// Возвращает `true`, если клиент работает в онлайн-режиме.
    pub fn is_online(&self) -> bool {
        self.online
    }

    /// Возвращает последний измеренный пинг (RTT в миллисекундах) или `-1`, если замера ещё не было.
    pub fn rtt_ms(&self) -> i32 {
        self.rtt_ms.map_or(-1, |ms| ms as i32)
    }

    /// Забирает последнюю ошибку от сервера (`ActionError`), если она пришла.
    pub fn take_last_error(&mut self) -> Option<String> {
        self.last_error.take()
    }

    /// Возвращает `player_id` текущего игрока в онлайн-сессии (если `Welcome` уже пришёл).
    pub fn my_player_id(&self) -> Option<u32> {
        self.my_player_id
    }

    /// Возвращает список чужих баз из последнего `WorldSnapshot`.
    pub fn other_bases(&self) -> &[BaseSnapshot] {
        &self.other_bases
    }

    /// Возвращает список всех дронов из последнего `WorldSnapshot`.
    pub fn drones(&self) -> &[DroneSnapshot] {
        &self.drones
    }

    /// Забирает следующий готовый бинарный пакет для отправки через `WebSocket.send()` за O(1).
    pub fn take_outgoing(&mut self) -> Option<Vec<u8>> {
        self.outbox.pop_front()
    }

    /// Кодирует пакет `ClientMsg::Ping` для периодического замера RTT.
    pub fn build_ping(now_ms: u32) -> Vec<u8> {
        stratio_protocol::encode_client(&ClientMsg::Ping {
            client_ts_ms: now_ms,
        })
        .unwrap_or_default()
    }

    /// Ставит в очередь команду стройки и запоминает её в `pending_cmds` для предикта.
    pub fn queue_build(&mut self, slot: SlotId, kind: BuildingKind) {
        if !self.online {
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

    /// Ставит в очередь команду апгрейда и запоминает её в `pending_cmds`.
    pub fn queue_upgrade(&mut self, slot: SlotId) {
        if !self.online {
            return;
        }
        let seq = self.alloc_seq();
        self.push_pending(seq, PendingAction::Upgrade(slot));
        self.push_msg(&ClientMsg::Upgrade {
            seq,
            slot: encode_slot(slot),
        });
    }

    /// Ставит в очередь команду ремонта и запоминает её в `pending_cmds`.
    pub fn queue_repair(&mut self, slot: SlotId) {
        if !self.online {
            return;
        }
        let seq = self.alloc_seq();
        self.push_pending(seq, PendingAction::Repair(slot));
        self.push_msg(&ClientMsg::Repair {
            seq,
            slot: encode_slot(slot),
        });
    }

    /// Ставит в очередь команду продажи и запоминает её в `pending_cmds`.
    pub fn queue_sell(&mut self, slot: SlotId) {
        if !self.online {
            return;
        }
        let seq = self.alloc_seq();
        self.push_pending(seq, PendingAction::Sell(slot));
        self.push_msg(&ClientMsg::Sell {
            seq,
            slot: encode_slot(slot),
        });
    }

    /// Ставит в очередь смену режима Казармы (пауза + тип дрона).
    pub fn queue_barracks_mode(&mut self, slot: SlotId, paused: bool, drone_kind: DroneKind) {
        if !self.online {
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

    /// Отправляет приказ отряду дронов лететь в точку `(x, y)`.
    pub fn send_squad_order_point(&mut self, x: f32, y: f32) {
        if !self.online {
            return;
        }
        self.push_msg(&ClientMsg::SquadOrderPoint { x, y });
    }

    /// Отправляет переключение тумблера «Автоподкрепление».
    pub fn send_auto_reinforce(&mut self, enabled: bool) {
        if !self.online {
            return;
        }
        self.push_msg(&ClientMsg::SquadSetAutoReinforce { enabled });
    }

    /// Отправляет команду «Домой» (отзыв всех дронов в гарнизон).
    pub fn send_recall_home(&mut self) {
        if !self.online {
            return;
        }
        self.push_msg(&ClientMsg::SquadRecallHome);
    }

    /// Обрабатывает входящий бинарный пакет от сервера (`ServerMsg`).
    /// Возвращает `true`, если изменилось визуальное состояние арены (нужно перерисовать базу/камеру).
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
            ServerMsg::ActionError { seq, code } => {
                if seq > 0 {
                    self.pending_cmds.retain(|cmd| cmd.seq != seq);
                }
                self.last_error = Some(format_error_code(code, seq));
                false
            }
            ServerMsg::Snapshot(snap) => {
                economy.energy = snap.energy;
                economy.essence = snap.essence;
                *auto_reinforce = snap.auto_reinforce;
                *squad_target = match snap.squad_target {
                    Some((x, y)) => SquadTarget::Point { x, y },
                    None => SquadTarget::None,
                };
                self.drones = snap.drones;
                self.other_bases.clear();

                let mut applied_mine = false;
                for entry in snap.bases {
                    if Some(entry.player_id) == self.my_player_id {
                        *base_origin = (entry.x, entry.y);
                        let recenter = !self.centered_once;
                        self.centered_once = true;
                        camera.set_base_origin(entry.x, entry.y, recenter);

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

                // Удаляем команды, которые сервер уже подтвердил (`seq <= last_ack_seq`),
                // и повторно накатываем (replay) оставшиеся неподтверждённые команды поверх снимка,
                // чтобы локальный предикт стройки не мигал и не откатывался каждые 50 мс.
                self.pending_cmds.retain(|cmd| cmd.seq > snap.last_ack_seq);
                if applied_mine {
                    self.replay_pending(base, economy, balance);
                }
                true
            }
        }
    }

    /// Повторно применяет неподтверждённые команды из `pending_cmds` поверх авторитетного снимка.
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

/// Переводит `NetSlot` в локальный `SlotId` (используется и при отрисовке чужих баз).
pub fn decode_slot(slot: NetSlot) -> Option<SlotId> {
    match slot {
        NetSlot::Full { q, r } => Some(SlotId::Full(AxialCoord { q, r })),
        NetSlot::Rhombus { q, r, sector } => {
            Rhombus::from_index(sector).map(|rh| SlotId::Rhombus(AxialCoord { q, r }, rh))
        }
    }
}

/// Переводит `NetBuildingKind` в `BuildingKind`.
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

pub fn decode_drone_kind(kind: NetDroneKind) -> DroneKind {
    match kind {
        NetDroneKind::Raider => DroneKind::Raider,
        NetDroneKind::Shooter => DroneKind::Shooter,
        NetDroneKind::Titan => DroneKind::Titan,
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
        format!("Join error: {label}")
    } else {
        format!("Action #{seq} rejected: {label}")
    }
}
