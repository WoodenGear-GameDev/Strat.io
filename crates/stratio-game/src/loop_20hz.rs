//! Фиксированный цикл игровой комнаты `20` Гц (`50` мс) поверх `WorldState` и тумана войны.
//! Опирается на docs/network_and_meta.md §1, §3 и docs/architecture.md §8.

use std::collections::HashMap;
use std::time::Duration;

use stratio_core::BalanceConfig;
use stratio_core::ai::{self, AiState};
use stratio_core::building::{self, BuildingKind, SlotId};
use stratio_core::drone::DroneKind;
use stratio_core::grid::{AxialCoord, Rhombus};
use stratio_core::world::{PlayerBase, WorldState};
use stratio_protocol::{
    ClientMsg, ErrorCode, NetBuildingKind, NetDroneKind, NetSlot, ServerMsg,
};
use tokio::sync::{mpsc, oneshot};

use crate::outbound::{self, ClientReceiver, ClientSender};
use crate::visibility;

/// Шаг фиксированного тика сервера: `50` мс (`20` Гц).
const TICK_DT_SEC: f32 = 0.05;
const TICK_INTERVAL: Duration = Duration::from_millis(50);
const ROOM_EVENTS_CAP: usize = 512;
/// Период рассылки `MatchLeaderboard` в тиках (`20` тиков = `1` Гц).
const LEADERBOARD_EVERY_TICKS: u32 = 20;

/// События, которые WS-сессии отправляют в единый цикл комнаты `20` Гц.
pub enum RoomEvent {
    Join {
        nickname: String,
        reply: oneshot::Sender<Result<(u32, ClientReceiver), ErrorCode>>,
    },
    ClientPacket { player_id: u32, msg: ClientMsg },
    Disconnect { player_id: u32 },
}

/// Запускает фоновую задачу цикла `20` Гц для комнаты `room_id = 0`.
pub fn spawn_room_loop(balance: BalanceConfig) -> mpsc::Sender<RoomEvent> {
    let (tx, rx) = mpsc::channel(ROOM_EVENTS_CAP);
    tokio::spawn(run_room_loop(balance, rx));
    tx
}

async fn run_room_loop(balance: BalanceConfig, mut rx: mpsc::Receiver<RoomEvent>) {
    let mut world = WorldState::new(&balance);
    let mut ai = AiState::new(&balance);
    let mut clients: HashMap<u32, ClientSender> = HashMap::new();
    let mut ticker = tokio::time::interval(TICK_INTERVAL);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        tokio::select! {
            _ = ticker.tick() => {
                // Фаза 1: системные действия директора и команды ИИ (Ульи + PvP-боты).
                let (ai_cmds, room_actions) =
                    ai::collect_ai_commands(&world, &mut ai, TICK_DT_SEC, &balance);
                for action in room_actions {
                    world.apply_room_action(action, &balance);
                }
                for (participant_id, cmd) in ai_cmds {
                    world.apply_command(participant_id, cmd, &balance);
                }
                world.step_tick(TICK_DT_SEC, &balance);
                send_game_overs(&mut world, &mut clients);
                visibility::degrade_hidden_squad_targets(&mut world, &balance);
                broadcast_snapshots(&world, &clients, &balance);
                if world.tick() % LEADERBOARD_EVERY_TICKS == 0 {
                    broadcast_leaderboard(&world, &clients);
                }
            }
            Some(event) = rx.recv() => {
                handle_event(event, &mut world, &mut clients, &balance);
            }
            else => break,
        }
    }
}

fn handle_event(
    event: RoomEvent,
    world: &mut WorldState,
    clients: &mut HashMap<u32, ClientSender>,
    balance: &BalanceConfig,
) {
    match event {
        RoomEvent::Join { nickname, reply } => {
            let Some(player_id) = world.add_player(nickname, balance) else {
                let _ = reply.send(Err(ErrorCode::RoomFull));
                return;
            };
            let (sender, receiver) = outbound::channel();
            clients.insert(player_id, sender);
            let _ = reply.send(Ok((player_id, receiver)));
        }
        RoomEvent::ClientPacket { player_id, msg } => {
            handle_client_msg(player_id, msg, world, clients, balance);
        }
        RoomEvent::Disconnect { player_id } => {
            world.remove_player(player_id);
            clients.remove(&player_id);
        }
    }
}

fn handle_client_msg(
    player_id: u32,
    msg: ClientMsg,
    world: &mut WorldState,
    clients: &HashMap<u32, ClientSender>,
    balance: &BalanceConfig,
) {
    let Some(sender) = clients.get(&player_id) else {
        return;
    };

    match msg {
        ClientMsg::Ping { client_ts_ms } => {
            let pong = ServerMsg::Pong {
                client_ts_ms,
                server_tick: world.tick(),
            };
            if let Ok(bytes) = stratio_protocol::encode_server(&pong) {
                sender.send_control(bytes);
            }
            return;
        }
        ClientMsg::SquadOrderPoint { x, y } => {
            if x.is_finite() && y.is_finite() {
                world.order_squad_point(player_id, x, y, balance);
            }
            return;
        }
        ClientMsg::SquadOrderEntity {
            target_player_id,
            slot,
        } => {
            if let Some(decoded) = decode_slot(slot) {
                world.order_squad_entity(player_id, target_player_id, decoded, balance);
            }
            return;
        }
        ClientMsg::SquadSetAutoReinforce { enabled } => {
            world.set_auto_reinforce(player_id, enabled);
            return;
        }
        ClientMsg::SquadRecallHome => {
            world.recall_squad_home(player_id);
            return;
        }
        ClientMsg::BaseMove { x, y } => {
            if x.is_finite() && y.is_finite() {
                world.set_base_move(player_id, x, y);
            }
            return;
        }
        ClientMsg::BaseTeleport { x, y } => {
            if let Err(not_enough_energy) = world.start_teleport(player_id, x, y, balance) {
                let code = if not_enough_energy {
                    ErrorCode::NotEnoughResources
                } else {
                    ErrorCode::InvalidSlot
                };
                send_action_error(sender, 0, code);
            }
            return;
        }
        ClientMsg::SetFocus {
            target_player_id,
            slot,
        } => {
            if let Some(decoded) = decode_slot(slot) {
                world.set_manual_focus(player_id, target_player_id, decoded);
            }
            return;
        }
        _ => {}
    }

    let Some(base) = world.base_mut(player_id) else {
        return;
    };

    let (seq, result) = match msg {
        ClientMsg::Build { seq, slot, kind } => (seq, apply_build(base, slot, kind, balance)),
        ClientMsg::Upgrade { seq, slot } => (seq, apply_upgrade(base, slot, balance)),
        ClientMsg::Repair { seq, slot } => (seq, apply_repair(base, slot, balance)),
        ClientMsg::Sell { seq, slot } => (seq, apply_sell(base, slot, balance)),
        ClientMsg::SetBarracksMode {
            seq,
            slot,
            paused,
            drone_kind,
        } => (
            seq,
            apply_barracks_mode(base, slot, paused, drone_kind, balance),
        ),
        ClientMsg::SetTurretMode { seq, slot, mode } => {
            (seq, apply_turret_mode(base, slot, mode, balance))
        }
        _ => return,
    };

    base.last_ack_seq = base.last_ack_seq.max(seq);
    if let Err(code) = result {
        send_action_error(sender, seq, code);
    }
}

fn send_action_error(sender: &ClientSender, seq: u32, code: ErrorCode) {
    let err = ServerMsg::ActionError { seq, code };
    if let Ok(bytes) = stratio_protocol::encode_server(&err) {
        sender.send_control(bytes);
    }
}

fn send_game_overs(world: &mut WorldState, clients: &mut HashMap<u32, ClientSender>) {
    for ev in world.take_game_overs() {
        if let Some(sender) = clients.get(&ev.player_id) {
            let msg = ServerMsg::GameOver {
                score: ev.score,
                survival_sec: ev.survival_sec,
                kills: ev.kills,
                buildings_destroyed: ev.buildings_destroyed,
                reason: ev.reason,
            };
            if let Ok(bytes) = stratio_protocol::encode_server(&msg) {
                sender.send_control(bytes);
            }
        }
    }
}

fn broadcast_snapshots(
    world: &WorldState,
    clients: &HashMap<u32, ClientSender>,
    balance: &BalanceConfig,
) {
    for (&player_id, sender) in clients {
        let Some(snap) = visibility::build_player_snapshot(player_id, world, balance) else {
            continue;
        };
        if let Ok(bytes) = stratio_protocol::encode_server(&ServerMsg::Snapshot(snap)) {
            sender.send_snapshot(bytes);
        }
    }
}

fn broadcast_leaderboard(world: &WorldState, clients: &HashMap<u32, ClientSender>) {
    if clients.is_empty() {
        return;
    }
    let msg = ServerMsg::MatchLeaderboard {
        entries: visibility::build_match_leaderboard(world),
    };
    let Ok(bytes) = stratio_protocol::encode_server(&msg) else {
        return;
    };
    for sender in clients.values() {
        sender.send_control(bytes.clone());
    }
}

fn apply_build(
    base: &mut PlayerBase,
    slot: NetSlot,
    kind: NetBuildingKind,
    balance: &BalanceConfig,
) -> Result<(), ErrorCode> {
    let slot = decode_slot(slot).ok_or(ErrorCode::InvalidSlot)?;
    let kind = decode_kind(kind);
    if !building::can_place(&base.grid, slot, kind) {
        return Err(ErrorCode::InvalidSlot);
    }
    if building::build(&mut base.grid, &mut base.economy, slot, kind, balance) {
        Ok(())
    } else {
        Err(ErrorCode::NotEnoughResources)
    }
}

fn apply_upgrade(
    base: &mut PlayerBase,
    slot: NetSlot,
    balance: &BalanceConfig,
) -> Result<(), ErrorCode> {
    let slot = decode_slot(slot).ok_or(ErrorCode::InvalidSlot)?;
    if !building::can_upgrade(&base.grid, slot) {
        return Err(ErrorCode::InvalidSlot);
    }
    let is_hq = base
        .grid
        .buildings()
        .get(&slot)
        .is_some_and(|b| b.kind == BuildingKind::Hq);
    if building::upgrade(&mut base.grid, &mut base.economy, slot, balance) {
        if is_hq {
            base.on_hq_upgraded(balance);
        }
        Ok(())
    } else {
        Err(ErrorCode::NotEnoughResources)
    }
}

fn apply_repair(
    base: &mut PlayerBase,
    slot: NetSlot,
    balance: &BalanceConfig,
) -> Result<(), ErrorCode> {
    let slot = decode_slot(slot).ok_or(ErrorCode::InvalidSlot)?;
    let needs_repair = base
        .grid
        .buildings()
        .get(&slot)
        .is_some_and(|b| b.repair.is_none() && b.hp < b.max_hp);
    if !needs_repair {
        return Err(ErrorCode::InvalidSlot);
    }
    if building::start_repair(&mut base.grid, &mut base.economy, slot, balance) {
        Ok(())
    } else {
        Err(ErrorCode::NotEnoughResources)
    }
}

fn apply_sell(
    base: &mut PlayerBase,
    slot: NetSlot,
    balance: &BalanceConfig,
) -> Result<(), ErrorCode> {
    let slot = decode_slot(slot).ok_or(ErrorCode::InvalidSlot)?;
    if building::sell(&mut base.grid, &mut base.economy, slot, balance) {
        Ok(())
    } else {
        Err(ErrorCode::InvalidSlot)
    }
}

fn apply_barracks_mode(
    base: &mut PlayerBase,
    slot: NetSlot,
    paused: bool,
    drone_kind: NetDroneKind,
    balance: &BalanceConfig,
) -> Result<(), ErrorCode> {
    let slot = decode_slot(slot).ok_or(ErrorCode::InvalidSlot)?;
    let kind = decode_drone_kind(drone_kind);
    if building::set_barracks_mode(&mut base.grid, slot, paused, kind, balance) {
        Ok(())
    } else {
        Err(ErrorCode::InvalidSlot)
    }
}

fn apply_turret_mode(
    base: &mut PlayerBase,
    slot: NetSlot,
    mode: u8,
    balance: &BalanceConfig,
) -> Result<(), ErrorCode> {
    let slot = decode_slot(slot).ok_or(ErrorCode::InvalidSlot)?;
    if building::set_turret_mode(&mut base.grid, slot, mode, balance) {
        Ok(())
    } else {
        Err(ErrorCode::InvalidSlot)
    }
}

fn decode_slot(slot: NetSlot) -> Option<SlotId> {
    match slot {
        NetSlot::Full { q, r } => Some(SlotId::Full(AxialCoord { q, r })),
        NetSlot::Rhombus { q, r, sector } => {
            Rhombus::from_index(sector).map(|rh| SlotId::Rhombus(AxialCoord { q, r }, rh))
        }
    }
}

fn decode_kind(kind: NetBuildingKind) -> BuildingKind {
    match kind {
        NetBuildingKind::Hq => BuildingKind::Hq,
        NetBuildingKind::Generator => BuildingKind::Generator,
        NetBuildingKind::Turret => BuildingKind::Turret,
        NetBuildingKind::Barracks => BuildingKind::Barracks,
        NetBuildingKind::Node => BuildingKind::Node,
        NetBuildingKind::Engine => BuildingKind::Engine,
    }
}

fn decode_drone_kind(kind: NetDroneKind) -> DroneKind {
    match kind {
        NetDroneKind::Raider => DroneKind::Raider,
        NetDroneKind::Shooter => DroneKind::Shooter,
        NetDroneKind::Titan => DroneKind::Titan,
    }
}
