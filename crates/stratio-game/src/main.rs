use std::collections::HashMap;
use std::io;
use std::net::SocketAddr;
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use axum::Router;
use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::response::IntoResponse;
use axum::routing::get;
use futures_util::{SinkExt, StreamExt};
use stratio_core::World;
use stratio_protocol::{
    BalanceConfig, ClientMsg, PROTOCOL_VERSION, PlayerId, ServerMsg, decode_client_msg,
    encode_server_msg,
};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, watch};

// Внутренний ID TCP/WebSocket-соединения (отличается от игрового PlayerId).
type ConnId = u64;

// Сообщения от сетевых задач клиентов в единую игровую комнату `run_room`.
// Благодаря каналу `World` принадлежит только одной задаче — `Mutex` не нужен.
enum RoomCmd {
    Join {
        conn_id: ConnId,
        // Надёжная очередь для редких контрольных сообщений (Welcome, Pong).
        ctrl_tx: mpsc::UnboundedSender<Vec<u8>>,
        // Перезаписываемый слот для частых снапшотов (защита от bufferbloat).
        snap_tx: watch::Sender<Option<Vec<u8>>>,
    },
    MoveDot {
        conn_id: ConnId,
        seq: u32,
        target_x: f32,
        target_y: f32,
    },
    Disconnect {
        conn_id: ConnId,
    },
}

// Данные подключённого игрока, которые хранит комната.
struct PlayerConn {
    player_id: PlayerId,
    snap_tx: watch::Sender<Option<Vec<u8>>>,
    // Счётчик команд за текущий тик; сбрасывается в 0 на каждом тике 20 Гц.
    cmds_this_tick: u8,
}

// Общее состояние Axum-роутера; клонируется дёшево (внутри Arc и канал-отправитель).
#[derive(Clone)]
struct AppState {
    room_tx: mpsc::UnboundedSender<RoomCmd>,
    // Потокобезопасный атомарный счётчик для выдачи уникальных ConnId.
    next_conn_id: Arc<AtomicU64>,
    // Флаг `DEV_OPEN_AUTH=1` разрешает вход без подписанного join_token.
    dev_open_auth: bool,
    // Сетевые лимиты из единого `BalanceConfig`.
    max_ws_frame_bytes: usize,
}

// Обёртка над TcpListener, чтобы на КАЖДОМ принятом соединении включать TCP_NODELAY.
// Без этого ОС может задерживать маленькие игровые пакеты до ~40 мс (алгоритм Нагла).
struct NoDelayListener(TcpListener);

impl axum::serve::Listener for NoDelayListener {
    type Io = TcpStream;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Self::Io, Self::Addr) {
        loop {
            match self.0.accept().await {
                Ok((stream, addr)) => {
                    // Отключаем алгоритм Нагла; ошибку игнорируем, если сокет уже закрылся.
                    let _ = stream.set_nodelay(true);
                    return (stream, addr);
                }
                Err(_) => {
                    // При временной ошибке accept (например, лимит файловых дескрипторов)
                    // делаем короткую паузу вместо бесконечного спина CPU.
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            }
        }
    }

    fn local_addr(&self) -> io::Result<Self::Addr> {
        self.0.local_addr()
    }
}

// Макрос `#[tokio::main]` поднимает асинхронный рантайм Tokio и запускает `main`.
// Возвращаем `ExitCode` вместо `.unwrap()`, чтобы не паниковать при ошибках запуска.
#[tokio::main]
async fn main() -> ExitCode {
    let bind_addr = std::env::var("BIND_ADDR").unwrap_or_else(|_| "127.0.0.1:8080".to_owned());
    let dev_open_auth = std::env::var("DEV_OPEN_AUTH").ok().as_deref() == Some("1");

    let cfg = BalanceConfig::default_config();
    // Создаём канал команд и запускаем фоновую задачу игровой комнаты на 20 Гц.
    let (room_tx, room_rx) = mpsc::unbounded_channel();
    tokio::spawn(run_room(room_rx, cfg));

    let state = AppState {
        room_tx,
        next_conn_id: Arc::new(AtomicU64::new(1)),
        dev_open_auth,
        max_ws_frame_bytes: cfg.net.max_ws_frame_bytes,
    };

    // Единственный HTTP-маршрут: апгрейд до бинарного WebSocket.
    let app = Router::new()
        .route("/ws", get(ws_handler))
        .with_state(state);

    let listener = match TcpListener::bind(&bind_addr).await {
        Ok(l) => l,
        Err(err) => {
            eprintln!("failed to bind {bind_addr}: {err}");
            return ExitCode::FAILURE;
        }
    };

    println!(
        "stratio-game listening on ws://{bind_addr}/ws (DEV_OPEN_AUTH={})",
        u8::from(dev_open_auth)
    );

    if let Err(err) = axum::serve(NoDelayListener(listener), app).await {
        eprintln!("server error: {err}");
        return ExitCode::FAILURE;
    }

    ExitCode::SUCCESS
}

// Обработчик `GET /ws`: задаёт жёсткий лимит фрейма из `BalanceConfig::net` до начала обмена данными.
async fn ws_handler(ws: WebSocketUpgrade, State(state): State<AppState>) -> impl IntoResponse {
    ws.max_frame_size(state.max_ws_frame_bytes)
        .max_message_size(state.max_ws_frame_bytes)
        .on_upgrade(move |socket| handle_socket(socket, state))
}

// Жизненный цикл одного WebSocket-подключения:
// 1) задача `writer` отправляет пакеты клиенту;
// 2) текущий цикл читает входящие фреймы и пересылает команды в `run_room`.
async fn handle_socket(socket: WebSocket, state: AppState) {
    let conn_id = state.next_conn_id.fetch_add(1, Ordering::Relaxed);
    // Разделяем сокет на независимые половинки отправки и приёма.
    let (mut ws_tx, mut ws_rx) = socket.split();
    let (ctrl_tx, mut ctrl_rx) = mpsc::unbounded_channel::<Vec<u8>>();
    let (snap_tx, mut snap_rx) = watch::channel::<Option<Vec<u8>>>(None);

    // Фоновая задача отправки: слушает оба канала через `tokio::select!`.
    let writer = tokio::spawn(async move {
        loop {
            tokio::select! {
                // `biased;` гарантирует, что контрольные сообщения (Welcome/Pong)
                // всегда отправляются раньше очередного снапшота.
                biased;
                maybe_ctrl = ctrl_rx.recv() => {
                    let Some(bytes) = maybe_ctrl else {
                        break;
                    };
                    if ws_tx.send(Message::Binary(bytes.into())).await.is_err() {
                        break;
                    }
                }
                changed = snap_rx.changed() => {
                    if changed.is_err() {
                        break;
                    }
                    // Забираем только САМЫЙ СВЕЖИЙ снапшот (старые автоматически перезаписаны).
                    let latest = snap_rx.borrow_and_update().clone();
                    if let Some(bytes) = latest
                        && ws_tx.send(Message::Binary(bytes.into())).await.is_err()
                    {
                        break;
                    }
                }
            }
        }
    });

    // Цикл чтения входящих бинарных фреймов от клиента.
    let mut joined = false;
    while let Some(Ok(frame)) = ws_rx.next().await {
        // Принимаем только бинарные сообщения (postcard); текстовые игнорируем, Close завершает цикл.
        let Message::Binary(payload) = frame else {
            if matches!(frame, Message::Close(_)) {
                break;
            }
            continue;
        };

        if payload.len() > state.max_ws_frame_bytes {
            break;
        }

        // Битый бинарный пакет сразу разрывает соединение (без паники).
        let Ok(msg) = decode_client_msg(&payload) else {
            break;
        };

        match msg {
            ClientMsg::Join {
                protocol_version,
                nickname: _,
            } => {
                // Повторный Join, отключённый DEV_OPEN_AUTH или чужая версия протокола -> закрываем сокет.
                if joined || !state.dev_open_auth || protocol_version != PROTOCOL_VERSION {
                    break;
                }
                joined = true;
                if state
                    .room_tx
                    .send(RoomCmd::Join {
                        conn_id,
                        ctrl_tx: ctrl_tx.clone(),
                        snap_tx: snap_tx.clone(),
                    })
                    .is_err()
                {
                    break;
                }
            }
            ClientMsg::MoveDot {
                seq,
                target_x,
                target_y,
            } => {
                if !joined {
                    continue;
                }
                if state
                    .room_tx
                    .send(RoomCmd::MoveDot {
                        conn_id,
                        seq,
                        target_x,
                        target_y,
                    })
                    .is_err()
                {
                    break;
                }
            }
            ClientMsg::Ping { client_ms } => {
                // Отвечаем Pong сразу из сетевой задачи (мимо тика 20 Гц),
                // чтобы измеренный клиентом RTT не включал лишние 0..50 мс ожидания тика.
                if let Ok(bytes) = encode_server_msg(&ServerMsg::Pong { client_ms })
                    && ctrl_tx.send(bytes).is_err()
                {
                    break;
                }
            }
        }
    }

    // Клиент отключился: удаляем его из мира и останавливаем задачу отправки.
    if joined {
        let _ = state.room_tx.send(RoomCmd::Disconnect { conn_id });
    }
    drop(ctrl_tx);
    drop(snap_tx);
    writer.abort();
}

// Единый цикл симуляции комнаты (20 Гц).
// Владеет `World` и списком активных соединений без блокировок.
async fn run_room(mut room_rx: mpsc::UnboundedReceiver<RoomCmd>, cfg: BalanceConfig) {
    let mut world = World::new();
    let mut players: HashMap<ConnId, PlayerConn> = HashMap::new();

    let tick_hz = u64::from(cfg.tick_rate_hz.max(1));
    let dt = 1.0 / (tick_hz as f32);
    let mut ticker = tokio::time::interval(Duration::from_millis(1000 / tick_hz));
    // Если сервер на мгновение затормозил, пропускаем накопившиеся тики вместо «догоняющей» очереди.
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        tokio::select! {
            // Ветка 1: сработал таймер очередного тика (каждые 50 мс при 20 Гц).
            _ = ticker.tick() => {
                // Сбрасываем лимит команд на новый тик для всех игроков.
                for player in players.values_mut() {
                    player.cmds_this_tick = 0;
                }

                // Шагаем детерминированную симуляцию.
                world.step(dt, &cfg);

                if players.is_empty() {
                    continue;
                }

                let tick = world.tick();
                let dots = world.snapshot_dots();

                // Рассылаем персональный Snapshot (со своим last_ack_seq) в watch-слот каждого игрока.
                for player in players.values() {
                    let msg = ServerMsg::Snapshot {
                        tick,
                        last_ack_seq: world.last_ack_seq(player.player_id),
                        dots: dots.clone(),
                    };
                    if let Ok(bytes) = encode_server_msg(&msg) {
                        // `watch::Sender::send` перезаписывает старое значение в слоте без очереди.
                        let _ = player.snap_tx.send(Some(bytes));
                    }
                }
            }
            // Ветка 2: пришла команда от одного из подключённых клиентов.
            maybe_cmd = room_rx.recv() => {
                let Some(cmd) = maybe_cmd else {
                    break;
                };
                match cmd {
                    RoomCmd::Join { conn_id, ctrl_tx, snap_tx } => {
                        let player_id = world.spawn_player(&cfg);
                        players.insert(
                            conn_id,
                            PlayerConn {
                                player_id,
                                snap_tx,
                                cmds_this_tick: 0,
                            },
                        );
                        let welcome = ServerMsg::Welcome {
                            player_id,
                            tick_rate_hz: cfg.tick_rate_hz,
                        };
                        if let Ok(bytes) = encode_server_msg(&welcome) {
                            let _ = ctrl_tx.send(bytes);
                        }
                    }
                    RoomCmd::MoveDot { conn_id, seq, target_x, target_y } => {
                        // Применяем команду, только если игрок не превысил лимит команд за тик из `cfg.net`.
                        if let Some(player) = players.get_mut(&conn_id)
                            && player.cmds_this_tick < cfg.net.max_cmds_per_tick
                        {
                            player.cmds_this_tick += 1;
                            world.set_move_target(player.player_id, seq, target_x, target_y, &cfg);
                        }
                    }
                    RoomCmd::Disconnect { conn_id } => {
                        if let Some(player) = players.remove(&conn_id) {
                            world.remove_player(player.player_id);
                        }
                    }
                }
            }
        }
    }
}
