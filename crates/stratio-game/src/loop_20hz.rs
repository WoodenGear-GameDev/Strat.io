//! Фиксированный цикл игровой комнаты `20` Гц (`50` мс) поверх `WorldState` и тумана войны.
//! Опирается на docs/network_and_meta.md §1, §3 и docs/architecture.md §8.

use std::collections::HashMap;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use stratio_core::BalanceConfig;
use stratio_core::ai::{self, AiState};
use stratio_core::building::{self, ActionError, BuildingKind, TurretMode};
use stratio_core::combat;
use stratio_core::drone::DroneKind;
use stratio_core::movement;
use stratio_core::world::WorldState;
use stratio_protocol::{ClientMsg, ErrorCode, ServerMsg};
use tokio::sync::{mpsc, oneshot};

use crate::outbound::{self, ClientReceiver, ClientSender};
use crate::visibility;

/// Шаг фиксированного тика сервера: `50` мс (`20` Гц).
const TICK_DT_SEC: f32 = 0.05;
const TICK_INTERVAL: Duration = Duration::from_millis(50);
const ROOM_EVENTS_CAP: usize = 512;
/// Период рассылки `MatchLeaderboard` в тиках (`20` тиков = `1` Гц).
const LEADERBOARD_EVERY_TICKS: u32 = 20;
/// Порог предупреждения о медленном тике (мс) при бюджете `50` мс для `20` Гц.
const SLOW_TICK_WARN_MS: f32 = 40.0;
/// Минимальный интервал между предупреждениями `Slow tick`, чтобы не забивать лог при перегрузке.
const SLOW_TICK_THROTTLE: Duration = Duration::from_secs(2);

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
    let match_seed = generate_room_seed();
    let mut world = WorldState::with_seed(&balance, match_seed);
    let mut ai = AiState::with_seed(&balance, match_seed);
    let mut clients: HashMap<u32, ClientSender> = HashMap::new();
    let mut ticker = tokio::time::interval(TICK_INTERVAL);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut tps_window: Option<(Instant, u32)> = None;
    let mut server_tps: f32 = 20.0;
    let mut last_slow_warn: Option<Instant> = None;

    loop {
        tokio::select! {
            _ = ticker.tick() => {
                let now = Instant::now();
                match &mut tps_window {
                    // Первый мгновенный тик `interval` лишь фиксирует старт окна, чтобы не завышать TPS до 21.
                    None => tps_window = Some((now, 0)),
                    Some((start, ticks)) => {
                        *ticks += 1;
                        let elapsed = now.duration_since(*start).as_secs_f32();
                        if elapsed >= 1.0 {
                            server_tps = *ticks as f32 / elapsed;
                            *start = now;
                            *ticks = 0;
                        }
                    }
                }
                // Фаза 1: системные действия директора и команды ИИ (Ульи + PvP-боты).
                let t_ai = Instant::now();
                let (ai_cmds, room_actions) =
                    ai::collect_ai_commands(&world, &mut ai, TICK_DT_SEC, &balance);
                for action in room_actions {
                    world.apply_room_action(action, &balance);
                }
                for (participant_id, cmd) in ai_cmds {
                    world.apply_command(participant_id, cmd, &balance);
                }
                let ai_ms = t_ai.elapsed().as_secs_f32() * 1000.0;

                let t_step = Instant::now();
                world.step_tick(TICK_DT_SEC, &balance);
                let step_ms = t_step.elapsed().as_secs_f32() * 1000.0;

                let t_snap = Instant::now();
                send_game_overs(&mut world, &mut clients);
                visibility::degrade_hidden_squad_targets(&mut world, &balance);
                broadcast_snapshots(&world, &clients, &balance);
                if world.tick % LEADERBOARD_EVERY_TICKS == 0 {
                    broadcast_leaderboard(&world, &clients);
                }
                let snap_ms = t_snap.elapsed().as_secs_f32() * 1000.0;

                let total_ms = ai_ms + step_ms + snap_ms;
                let can_warn =
                    last_slow_warn.is_none_or(|prev| prev.elapsed() >= SLOW_TICK_THROTTLE);
                if total_ms > SLOW_TICK_WARN_MS && can_warn {
                    eprintln!(
                        "[WARN] slow tick #{}: total={total_ms:.1}ms (ai={ai_ms:.1}ms step={step_ms:.1}ms snap={snap_ms:.1}ms) bases={} drones={} clients={}",
                        world.tick,
                        world.bases.len(),
                        world.drones.items.len(),
                        clients.len()
                    );
                    last_slow_warn = Some(Instant::now());
                }
            }
            Some(event) = rx.recv() => {
                handle_event(event, &mut world, &mut clients, &balance, server_tps);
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
    server_tps: f32,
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
            handle_client_msg(player_id, msg, world, clients, balance, server_tps);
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
    server_tps: f32,
) {
    let Some(sender) = clients.get(&player_id) else {
        return;
    };

    let sequenced: Option<(u32, Result<(), ActionError>)> = match msg {
        ClientMsg::Join { .. } => None,
        ClientMsg::Ping { client_ts_ms } => {
            let pong = ServerMsg::Pong {
                client_ts_ms,
                server_tick: world.tick,
                server_tps,
            };
            if let Ok(bytes) = stratio_protocol::encode_server(&pong) {
                sender.send_control(bytes);
            }
            None
        }
        ClientMsg::SquadOrderPoint { x, y } => {
            if x.is_finite() && y.is_finite() {
                world
                    .drones
                    .order_squad_point(&mut world.bases, player_id, x, y, balance);
            }
            None
        }
        ClientMsg::SquadOrderEntity {
            target_player_id,
            slot,
        } => {
            if let Some(decoded) = visibility::decode_slot(slot) {
                world.drones.order_squad_entity(
                    &mut world.bases,
                    player_id,
                    target_player_id,
                    decoded,
                    balance,
                );
            }
            None
        }
        ClientMsg::SquadSetAutoReinforce { enabled } => {
            if let Some(base) = world.bases.get_mut(&player_id) {
                base.squad.auto_reinforce = enabled;
            }
            None
        }
        ClientMsg::SquadRecallHome => {
            world.drones.recall_squad_home(&mut world.bases, player_id);
            None
        }
        ClientMsg::BaseMove { x, y } => {
            if x.is_finite() && y.is_finite()
                && let Some(base) = world.bases.get_mut(&player_id)
            {
                movement::set_base_move(base, x, y, balance);
            }
            None
        }
        ClientMsg::SetFocus {
            target_player_id,
            slot,
        } => {
            if let Some(decoded) = visibility::decode_slot(slot) {
                combat::set_manual_focus(&mut world.bases, player_id, target_player_id, decoded);
            }
            None
        }
        ClientMsg::BaseTeleport { seq, x, y } => {
            let res = if x.is_finite() && y.is_finite() {
                movement::start_teleport(
                    &mut world.bases,
                    &world.drones.items,
                    player_id,
                    x,
                    y,
                    balance,
                )
            } else {
                Err(ActionError::InvalidSlot)
            };
            Some((seq, res))
        }
        ClientMsg::Build { seq, slot, kind } => {
            let res = (|| {
                let decoded_slot = visibility::decode_slot(slot).ok_or(ActionError::InvalidSlot)?;
                let decoded_kind =
                    BuildingKind::from_u8(kind.to_u8()).ok_or(ActionError::InvalidSlot)?;
                let base = world.bases.get_mut(&player_id).ok_or(ActionError::InvalidSlot)?;
                building::build(
                    &mut base.grid,
                    &mut base.economy,
                    decoded_slot,
                    decoded_kind,
                    balance,
                )
            })();
            Some((seq, res))
        }
        ClientMsg::Upgrade { seq, slot } => {
            let res = visibility::decode_slot(slot)
                .ok_or(ActionError::InvalidSlot)
                .and_then(|decoded_slot| {
                    world
                        .upgrade_module(player_id, decoded_slot, balance)
                        .map(|_| ())
                });
            Some((seq, res))
        }
        ClientMsg::Repair { seq, slot } => {
            let res = (|| {
                let decoded_slot = visibility::decode_slot(slot).ok_or(ActionError::InvalidSlot)?;
                let base = world.bases.get_mut(&player_id).ok_or(ActionError::InvalidSlot)?;
                building::start_repair(&mut base.grid, &mut base.economy, decoded_slot, balance)
            })();
            Some((seq, res))
        }
        ClientMsg::Sell { seq, slot } => {
            let res = visibility::decode_slot(slot)
                .ok_or(ActionError::InvalidSlot)
                .and_then(|decoded| world.sell_building(player_id, decoded, balance));
            Some((seq, res))
        }
        ClientMsg::SetBarracksMode {
            seq,
            slot,
            paused,
            drone_kind,
        } => {
            let res = (|| {
                let decoded_slot = visibility::decode_slot(slot).ok_or(ActionError::InvalidSlot)?;
                let decoded_drone =
                    DroneKind::from_u8(drone_kind.to_u8()).ok_or(ActionError::InvalidSlot)?;
                let base = world.bases.get_mut(&player_id).ok_or(ActionError::InvalidSlot)?;
                building::set_barracks_mode(
                    &mut base.grid,
                    decoded_slot,
                    paused,
                    decoded_drone,
                    balance,
                )
            })();
            Some((seq, res))
        }
        ClientMsg::SetTurretMode { seq, slot, mode } => {
            let res = (|| {
                let decoded_slot = visibility::decode_slot(slot).ok_or(ActionError::InvalidSlot)?;
                let decoded_mode = TurretMode::from_u8(mode).ok_or(ActionError::InvalidSlot)?;
                let base = world.bases.get_mut(&player_id).ok_or(ActionError::InvalidSlot)?;
                building::set_turret_mode(&mut base.grid, decoded_slot, decoded_mode, balance)
            })();
            Some((seq, res))
        }
    };

    if let Some((seq, result)) = sequenced {
        if let Some(base) = world.bases.get_mut(&player_id) {
            base.last_ack_seq = base.last_ack_seq.max(seq);
        }
        if let Err(err) = result {
            let code = match err {
                ActionError::InvalidSlot => ErrorCode::InvalidSlot,
                ActionError::NotEnoughResources => ErrorCode::NotEnoughResources,
            };
            let msg = ServerMsg::ActionError { seq, code };
            if let Ok(bytes) = stratio_protocol::encode_server(&msg) {
                sender.send_control(bytes);
            }
        }
    }
}

fn send_game_overs(world: &mut WorldState, clients: &mut HashMap<u32, ClientSender>) {
    for ev in world.combat.take_game_overs() {
        // Удаляем погибшего игрока из `clients`, чтобы не слать ему пустые снапшоты 20 раз/с.
        if let Some(sender) = clients.remove(&ev.player_id) {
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
    if clients.is_empty() {
        return;
    }
    let global = visibility::collect_global_markers(world, balance);
    for (&player_id, sender) in clients {
        let Some(snap) = visibility::build_player_snapshot(player_id, world, &global, balance)
        else {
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

/// Генерирует уникальный стартовый сид комнаты из системного времени ОС (допустимо в `stratio-game`).
fn generate_room_seed() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(1, |dur| {
            let nanos = dur.as_nanos();
            (nanos as u64) ^ ((nanos >> 64) as u64)
        })
}
