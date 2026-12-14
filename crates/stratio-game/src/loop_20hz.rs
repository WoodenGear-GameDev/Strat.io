//! Фиксированный цикл игровой комнаты `20` Гц (`50` мс) поверх `WorldState` и тумана войны.
//! Опирается на docs/network_and_meta.md §1, §3 и docs/architecture.md §8:
//! - входящие игровые пакеты `ClientMsg` буферизуются и исполняются в Фазе 1 тика через единый
//!   `command::apply_command` вместе с командами ботов (`ClientMsg::Ping` отвечает сразу для RTT);
//! - сетевое поле `last_ack_seq` хранится здесь в `ClientSession`, не загрязняя `PlayerBase`.

use std::collections::HashMap;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use stratio_core::BalanceConfig;
use stratio_core::ai::{self, AiState};
use stratio_core::command::{self, GameCommand};
use stratio_core::tick;
use stratio_core::types::ActionError;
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

/// Серверная сессия одного живого игрока (исходящие каналы и подтверждённый `seq` предикта).
struct ClientSession {
    sender: ClientSender,
    last_ack_seq: u32,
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
    let mut clients: HashMap<u32, ClientSession> = HashMap::new();
    let mut pending_packets: Vec<(u32, ClientMsg)> = Vec::new();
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

                // Фаза 1: буферизованные команды живых игроков + системные действия и команды ИИ.
                let t_phase1 = Instant::now();
                for (player_id, msg) in pending_packets.drain(..) {
                    apply_buffered_client_msg(player_id, msg, &mut world, &mut clients, &balance);
                }
                let (ai_cmds, room_actions) =
                    ai::collect_ai_commands(&world, &mut ai, TICK_DT_SEC, &balance);
                for action in room_actions {
                    command::apply_room_action(&mut world, action, &balance);
                }
                for (participant_id, cmd) in ai_cmds {
                    let _ = command::apply_command(&mut world, participant_id, cmd, &balance);
                }
                let phase1_ms = t_phase1.elapsed().as_secs_f32() * 1000.0;

                // Фазы 2–5 внутри ядра (включая деградацию скрытых целей в тумане).
                let t_step = Instant::now();
                tick::step_tick(&mut world, TICK_DT_SEC, &balance);
                let step_ms = t_step.elapsed().as_secs_f32() * 1000.0;

                // Фаза 6: `GameOver`, персональные снапшоты по туману войны и таблица лидеров.
                let t_snap = Instant::now();
                send_game_overs(&mut world, &mut clients);
                broadcast_snapshots(&world, &clients, &balance);
                if world.tick % LEADERBOARD_EVERY_TICKS == 0 {
                    broadcast_leaderboard(&world, &clients);
                }
                let snap_ms = t_snap.elapsed().as_secs_f32() * 1000.0;

                let total_ms = phase1_ms + step_ms + snap_ms;
                let can_warn =
                    last_slow_warn.is_none_or(|prev| prev.elapsed() >= SLOW_TICK_THROTTLE);
                if total_ms > SLOW_TICK_WARN_MS && can_warn {
                    eprintln!(
                        "[WARN] slow tick #{}: total={total_ms:.1}ms (p1={phase1_ms:.1}ms step={step_ms:.1}ms snap={snap_ms:.1}ms) bases={} drones={} clients={}",
                        world.tick,
                        world.bases.len(),
                        world.drones.items.len(),
                        clients.len()
                    );
                    last_slow_warn = Some(Instant::now());
                }
            }
            Some(event) = rx.recv() => {
                handle_event(
                    event,
                    &mut world,
                    &mut clients,
                    &mut pending_packets,
                    &balance,
                    server_tps,
                );
            }
            else => break,
        }
    }
}

fn handle_event(
    event: RoomEvent,
    world: &mut WorldState,
    clients: &mut HashMap<u32, ClientSession>,
    pending_packets: &mut Vec<(u32, ClientMsg)>,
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
            clients.insert(
                player_id,
                ClientSession {
                    sender,
                    last_ack_seq: 0,
                },
            );
            let _ = reply.send(Ok((player_id, receiver)));
        }
        RoomEvent::ClientPacket { player_id, msg } => {
            // `Ping` обрабатываем сразу для точного RTT, остальные пакеты копим до Фазы 1 тика.
            if let ClientMsg::Ping { client_ts_ms } = msg {
                if let Some(session) = clients.get(&player_id) {
                    let pong = ServerMsg::Pong {
                        client_ts_ms,
                        server_tick: world.tick,
                        server_tps,
                    };
                    if let Ok(bytes) = stratio_protocol::encode_server(&pong) {
                        session.sender.send_control(bytes);
                    }
                }
                return;
            }
            pending_packets.push((player_id, msg));
        }
        RoomEvent::Disconnect { player_id } => {
            command::remove_player(world, player_id);
            clients.remove(&player_id);
        }
    }
}

/// Транслирует один буферизованный `ClientMsg` в `GameCommand` и исполняет через `command::apply_command`.
fn apply_buffered_client_msg(
    player_id: u32,
    msg: ClientMsg,
    world: &mut WorldState,
    clients: &mut HashMap<u32, ClientSession>,
    balance: &BalanceConfig,
) {
    if !clients.contains_key(&player_id) {
        return;
    }

    let (seq_opt, cmd_res): (Option<u32>, Result<Option<GameCommand>, ActionError>) = match msg {
        ClientMsg::Join { .. } | ClientMsg::Ping { .. } => (None, Ok(None)),
        ClientMsg::Build { seq, slot, kind } => (
            Some(seq),
            visibility::decode_slot(slot)
                .map(|s| {
                    Some(GameCommand::Build {
                        slot: s,
                        kind: visibility::decode_building_kind(kind),
                    })
                })
                .ok_or(ActionError::InvalidSlot),
        ),
        ClientMsg::Upgrade { seq, slot } => (
            Some(seq),
            visibility::decode_slot(slot)
                .map(|s| Some(GameCommand::Upgrade { slot: s }))
                .ok_or(ActionError::InvalidSlot),
        ),
        ClientMsg::Repair { seq, slot } => (
            Some(seq),
            visibility::decode_slot(slot)
                .map(|s| Some(GameCommand::Repair { slot: s }))
                .ok_or(ActionError::InvalidSlot),
        ),
        ClientMsg::Sell { seq, slot } => (
            Some(seq),
            visibility::decode_slot(slot)
                .map(|s| Some(GameCommand::Sell { slot: s }))
                .ok_or(ActionError::InvalidSlot),
        ),
        ClientMsg::SetBarracksMode {
            seq,
            slot,
            paused,
            drone_kind,
        } => (
            Some(seq),
            visibility::decode_slot(slot)
                .map(|s| {
                    Some(GameCommand::SetBarracksMode {
                        slot: s,
                        paused,
                        drone_kind: visibility::decode_drone_kind(drone_kind),
                    })
                })
                .ok_or(ActionError::InvalidSlot),
        ),
        ClientMsg::SetTurretMode { seq, slot, mode } => (
            Some(seq),
            visibility::decode_slot(slot)
                .map(|s| {
                    Some(GameCommand::SetTurretMode {
                        slot: s,
                        mode: visibility::decode_turret_mode(mode),
                    })
                })
                .ok_or(ActionError::InvalidSlot),
        ),
        ClientMsg::BaseTeleport { seq, x, y } => {
            (Some(seq), Ok(Some(GameCommand::BaseTeleport { x, y })))
        }
        ClientMsg::SquadOrderPoint { x, y } => (None, Ok(Some(GameCommand::SquadOrderPoint { x, y }))),
        ClientMsg::SquadOrderEntity {
            target_player_id,
            slot,
        } => (
            None,
            Ok(visibility::decode_slot(slot).map(|s| GameCommand::SquadOrderEntity {
                target_player_id,
                slot: s,
            })),
        ),
        ClientMsg::SquadSetAutoReinforce { enabled } => {
            (None, Ok(Some(GameCommand::SquadSetAutoReinforce { enabled })))
        }
        ClientMsg::SquadRecallHome => (None, Ok(Some(GameCommand::SquadRecallHome))),
        ClientMsg::BaseMove { x, y } => (None, Ok(Some(GameCommand::BaseMove { x, y }))),
        ClientMsg::SetFocus {
            target_player_id,
            slot,
        } => (
            None,
            Ok(visibility::decode_slot(slot).map(|s| GameCommand::SetFocus {
                target_player_id,
                slot: s,
            })),
        ),
    };

    let exec_result = match cmd_res {
        Ok(Some(cmd)) => command::apply_command(world, player_id, cmd, balance),
        Ok(None) => Ok(()),
        Err(err) => Err(err),
    };

    if let Some(seq) = seq_opt
        && let Some(session) = clients.get_mut(&player_id)
    {
        session.last_ack_seq = session.last_ack_seq.max(seq);
        if let Err(err) = exec_result {
            let code = match err {
                ActionError::InvalidSlot => ErrorCode::InvalidSlot,
                ActionError::NotEnoughResources => ErrorCode::NotEnoughResources,
            };
            let err_msg = ServerMsg::ActionError { seq, code };
            if let Ok(bytes) = stratio_protocol::encode_server(&err_msg) {
                session.sender.send_control(bytes);
            }
        }
    }
}

fn send_game_overs(world: &mut WorldState, clients: &mut HashMap<u32, ClientSession>) {
    for ev in world.combat.take_game_overs() {
        // Удаляем погибшего игрока из `clients`, чтобы не слать ему пустые снапшоты 20 раз/с;
        // `ws.rs` гарантированно дочитает `GameOver` из `control_rx` перед закрытием сокета.
        if let Some(session) = clients.remove(&ev.player_id) {
            let msg = ServerMsg::GameOver {
                score: ev.score,
                survival_sec: ev.survival_sec,
                kills: ev.kills,
                buildings_destroyed: ev.buildings_destroyed,
                reason: ev.reason,
            };
            if let Ok(bytes) = stratio_protocol::encode_server(&msg) {
                session.sender.send_control(bytes);
            }
        }
    }
}

fn broadcast_snapshots(
    world: &WorldState,
    clients: &HashMap<u32, ClientSession>,
    balance: &BalanceConfig,
) {
    if clients.is_empty() {
        return;
    }
    let global = visibility::collect_global_markers(world, balance);
    for (&player_id, session) in clients {
        let Some(snap) = visibility::build_player_snapshot(
            player_id,
            session.last_ack_seq,
            world,
            &global,
            balance,
        ) else {
            continue;
        };
        if let Ok(bytes) = stratio_protocol::encode_server(&ServerMsg::Snapshot(snap)) {
            session.sender.send_snapshot(bytes);
        }
    }
}

fn broadcast_leaderboard(world: &WorldState, clients: &HashMap<u32, ClientSession>) {
    if clients.is_empty() {
        return;
    }
    let msg = ServerMsg::MatchLeaderboard {
        entries: visibility::build_match_leaderboard(world),
    };
    let Ok(bytes) = stratio_protocol::encode_server(&msg) else {
        return;
    };
    for session in clients.values() {
        session.sender.send_control(bytes.clone());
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
