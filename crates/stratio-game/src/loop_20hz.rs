//! Фиксированный цикл игровой комнаты `20` Гц (`50` мс) поверх `WorldState` и тумана войны.
//! Опирается на docs/network_and_meta.md §1, §3 и docs/architecture.md §8:
//! - входящие игровые пакеты `ClientMsg` буферизуются и исполняются в Фазе 1 тика через единый
//!   `command::apply_command` вместе с командами ботов (`ClientMsg::Ping` отвечает сразу для RTT);
//! - сетевое поле `last_ack_seq` хранится здесь в `ClientSession`, не загрязняя `PlayerBase`.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use stratio_core::BalanceConfig;
use stratio_core::command;
use stratio_core::world::WorldState;
use stratio_protocol::{ClientMsg, ErrorCode, MatchResultPayload, ServerMetrics, ServerMsg};
use stratio_room::{LEADERBOARD_EVERY_TICKS, RoomCore, TICK_DT_SEC, visibility};
use tokio::sync::{mpsc, oneshot};

use crate::meta_client::MetaClient;
use crate::outbound::{self, ClientReceiver, ClientSender};

const TICK_INTERVAL: Duration = Duration::from_millis(50);
const ROOM_EVENTS_CAP: usize = 512;
/// Порог предупреждения о медленном тике (мс) при бюджете `50` мс для `20` Гц.
const SLOW_TICK_WARN_MS: f32 = 40.0;
/// Минимальный интервал между предупреждениями `Slow tick`, чтобы не забивать лог при перегрузке.
const SLOW_TICK_THROTTLE: Duration = Duration::from_secs(2);

/// События, которые WS-сессии отправляют в единый цикл комнаты `20` Гц.
pub enum RoomEvent {
    Join {
        nickname: String,
        account_id: Option<i64>,
        reply: oneshot::Sender<Result<(u32, ClientReceiver), ErrorCode>>,
    },
    ClientPacket { player_id: u32, msg: ClientMsg },
    Disconnect { player_id: u32 },
}

/// Серверная сессия одного живого игрока (исходящие каналы, `account_id` и `last_ack_seq` предикта).
struct ClientSession {
    sender: ClientSender,
    last_ack_seq: u32,
    account_id: Option<i64>,
}

/// Запускает фоновую задачу цикла `20` Гц для комнаты `room_id = 0`.
pub fn spawn_room_loop(
    balance: BalanceConfig,
    players_online: Arc<AtomicU32>,
    meta_client: Option<MetaClient>,
) -> mpsc::Sender<RoomEvent> {
    let (tx, rx) = mpsc::channel(ROOM_EVENTS_CAP);
    tokio::spawn(run_room_loop(balance, rx, players_online, meta_client));
    tx
}

async fn run_room_loop(
    balance: BalanceConfig,
    mut rx: mpsc::Receiver<RoomEvent>,
    players_online: Arc<AtomicU32>,
    meta_client: Option<MetaClient>,
) {
    let match_seed = generate_room_seed();
    let mut room = RoomCore::with_seed(balance, match_seed);
    let mut clients: HashMap<u32, ClientSession> = HashMap::new();
    let mut pending_packets: Vec<(u32, ClientMsg)> = Vec::new();
    let mut ticker = tokio::time::interval(TICK_INTERVAL);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut tps_window: Option<(Instant, u32)> = None;
    let mut server_tps: f32 = 20.0;
    let mut server_metrics = ServerMetrics::default();
    let mut tick_sum_ms: f32 = 0.0;
    let mut tick_peak_ms: f32 = 0.0;
    let mut peak_p1_ms: f32 = 0.0;
    let mut peak_step_ms: f32 = 0.0;
    let mut peak_snap_ms: f32 = 0.0;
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
                            server_metrics = ServerMetrics {
                                tick_avg_ms: tick_sum_ms / (*ticks).max(1) as f32,
                                tick_max_ms: tick_peak_ms,
                                p1_ms: peak_p1_ms,
                                step_ms: peak_step_ms,
                                snap_ms: peak_snap_ms,
                                bases: room.world.bases.len() as u16,
                                drones: room.world.drones.items.len() as u16,
                                clients: clients.len() as u16,
                            };
                            tick_sum_ms = 0.0;
                            tick_peak_ms = 0.0;
                            peak_p1_ms = 0.0;
                            peak_step_ms = 0.0;
                            peak_snap_ms = 0.0;
                            *start = now;
                            *ticks = 0;
                        }
                    }
                }

                // Фаза 1: буферизованные команды живых игроков + системные действия и команды ИИ.
                let t_phase1 = Instant::now();
                for (player_id, msg) in pending_packets.drain(..) {
                    apply_buffered_client_msg(player_id, msg, &mut room, &mut clients);
                }
                room.step_ai(TICK_DT_SEC);
                let phase1_ms = t_phase1.elapsed().as_secs_f32() * 1000.0;

                // Фазы 2–5 внутри ядра (включая деградацию скрытых целей в тумане).
                let t_step = Instant::now();
                room.step_world(TICK_DT_SEC);
                let step_ms = t_step.elapsed().as_secs_f32() * 1000.0;

                // Фаза 6: `GameOver`, персональные снапшоты по туману войны и таблица лидеров.
                let t_snap = Instant::now();
                send_game_overs(&mut room.world, &mut clients, &players_online, meta_client.as_ref());
                broadcast_snapshots(&room.world, &clients, &room.balance);
                if room.world.tick % LEADERBOARD_EVERY_TICKS == 0 {
                    broadcast_leaderboard(&room.world, &clients);
                }
                let snap_ms = t_snap.elapsed().as_secs_f32() * 1000.0;

                let total_ms = phase1_ms + step_ms + snap_ms;
                tick_sum_ms += total_ms;
                if total_ms >= tick_peak_ms {
                    tick_peak_ms = total_ms;
                    peak_p1_ms = phase1_ms;
                    peak_step_ms = step_ms;
                    peak_snap_ms = snap_ms;
                }
                let can_warn =
                    last_slow_warn.is_none_or(|prev| prev.elapsed() >= SLOW_TICK_THROTTLE);
                if total_ms > SLOW_TICK_WARN_MS && can_warn {
                    eprintln!(
                        "[WARN] slow tick #{}: total={total_ms:.1}ms (p1={phase1_ms:.1}ms step={step_ms:.1}ms snap={snap_ms:.1}ms) bases={} drones={} clients={}",
                        room.world.tick,
                        room.world.bases.len(),
                        room.world.drones.items.len(),
                        clients.len()
                    );
                    last_slow_warn = Some(Instant::now());
                }
            }
            Some(event) = rx.recv() => {
                handle_event(
                    event,
                    &mut room.world,
                    &mut clients,
                    &mut pending_packets,
                    &room.balance,
                    server_tps,
                    server_metrics,
                    &players_online,
                    meta_client.as_ref(),
                );
            }
            else => break,
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_event(
    event: RoomEvent,
    world: &mut WorldState,
    clients: &mut HashMap<u32, ClientSession>,
    pending_packets: &mut Vec<(u32, ClientMsg)>,
    balance: &BalanceConfig,
    server_tps: f32,
    server_metrics: ServerMetrics,
    players_online: &AtomicU32,
    meta_client: Option<&MetaClient>,
) {
    match event {
        RoomEvent::Join {
            nickname,
            account_id,
            reply,
        } => {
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
                    account_id,
                },
            );
            players_online.store(clients.len() as u32, Ordering::Relaxed);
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
                        metrics: server_metrics,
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
            if let Some(session) = clients.remove(&player_id) {
                if let Some(account_id) = session.account_id
                    && let Some(meta) = meta_client
                    && let Some(base) = world.bases.get(&player_id)
                {
                    meta.send_match_result(MatchResultPayload {
                        account_id,
                        score: base.score.round().max(0.0) as i64,
                        survival_sec: base.survival_sec.round().max(0.0) as i64,
                        kills: base.kills as i64,
                        buildings_destroyed: base.buildings_destroyed as i64,
                    });
                }
                players_online.store(clients.len() as u32, Ordering::Relaxed);
            }
            command::remove_player(world, player_id);
        }
    }
}

/// Транслирует один буферизованный `ClientMsg` в `GameCommand` через общий `RoomCore`.
fn apply_buffered_client_msg(
    player_id: u32,
    msg: ClientMsg,
    room: &mut RoomCore,
    clients: &mut HashMap<u32, ClientSession>,
) {
    if !clients.contains_key(&player_id) {
        return;
    }

    let (seq_opt, err_code) = room.apply_client_msg(player_id, msg);
    if let Some(seq) = seq_opt
        && let Some(session) = clients.get_mut(&player_id)
    {
        session.last_ack_seq = session.last_ack_seq.max(seq);
        if let Some(code) = err_code {
            let err_msg = ServerMsg::ActionError { seq, code };
            if let Ok(bytes) = stratio_protocol::encode_server(&err_msg) {
                session.sender.send_control(bytes);
            }
        }
    }
}

fn send_game_overs(
    world: &mut WorldState,
    clients: &mut HashMap<u32, ClientSession>,
    players_online: &AtomicU32,
    meta_client: Option<&MetaClient>,
) {
    for ev in world.combat.take_game_overs() {
        // Удаляем погибшего игрока из `clients`, чтобы не слать ему пустые снапшоты 20 раз/с
        // и не отправить повторный `match-result` при последующем `Disconnect`;
        // `ws.rs` гарантированно дочитает `GameOver` из `control_rx` перед закрытием сокета.
        if let Some(session) = clients.remove(&ev.player_id) {
            players_online.store(clients.len() as u32, Ordering::Relaxed);
            if let Some(account_id) = session.account_id
                && let Some(meta) = meta_client
            {
                meta.send_match_result(MatchResultPayload {
                    account_id,
                    score: ev.score as i64,
                    survival_sec: ev.survival_sec as i64,
                    kills: ev.kills as i64,
                    buildings_destroyed: ev.buildings_destroyed as i64,
                });
            }
            let msg = ServerMsg::GameOver {
                score: ev.score,
                survival_sec: ev.survival_sec,
                kills: ev.kills,
                buildings_destroyed: ev.buildings_destroyed,
                killer_name: ev.killer_name,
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
    let mut stamp = stratio_core::spatial::QueryStamp::new();
    for (&player_id, session) in clients {
        let Some(snap) = visibility::build_player_snapshot(
            player_id,
            session.last_ack_seq,
            world,
            &global,
            &mut stamp,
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
