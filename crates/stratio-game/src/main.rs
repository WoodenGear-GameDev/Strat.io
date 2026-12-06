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
        // Надёжная очередь для редких и событийных сообщений (Welcome, BaseLayout, Pong).
        ctrl_tx: mpsc::UnboundedSender<Vec<u8>>,
        // Перезаписываемый слот для частых снапшотов 20 Гц (защита от bufferbloat).
        snap_tx: watch::Sender<Option<Vec<u8>>>,
    },
    /// Игровая команда игрока (Build, Upgrade, Repair, Sell).
    GameAction {
        conn_id: ConnId,
        msg: ClientMsg,
    },
    Disconnect {
        conn_id: ConnId,
    },
}

// Данные подключённого игрока, которые хранит комната.
struct PlayerConn {
    /// `Some(id)` пока база игрока жива; `None` после `GameOver` до нового `Join` (респавна).
    player_id: Option<PlayerId>,
    /// Надёжный канал для событийных сообщений (`BaseLayout`, `Welcome`, `GameOver`).
    /// В отличие от `snap_tx` (watch), события здесь никогда не перезаписываются.
    ctrl_tx: mpsc::UnboundedSender<Vec<u8>>,
    snap_tx: watch::Sender<Option<Vec<u8>>>,
    /// Какую версию раскладки (`layout_version`) каждой базы этот клиент уже получил.
    /// Отсутствие ключа эквивалентно версии `0` («ещё ни разу не отправляли»).
    sent_layout_versions: HashMap<PlayerId, u32>,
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
                // Отключённый DEV_OPEN_AUTH или чужая версия протокола -> закрываем сокет.
                // Повторный `Join` разрешён после `GameOver` (проверяется в `run_room`).
                if !state.dev_open_auth || protocol_version != PROTOCOL_VERSION {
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
            ClientMsg::Build { .. }
            | ClientMsg::Upgrade { .. }
            | ClientMsg::Repair { .. }
            | ClientMsg::Sell { .. }
            | ClientMsg::SetBaseFocus { .. } => {
                if !joined {
                    continue;
                }
                if state
                    .room_tx
                    .send(RoomCmd::GameAction { conn_id, msg })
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

                // 0. Рассылаем `GameOver` игрокам, чьё Ядро погибло на этом тике,
                // и переводим их соединение в режим ожидания повторного `Join` (`player_id = None`).
                for ev in world.take_game_over_events() {
                    for player in players.values_mut() {
                        player.sent_layout_versions.remove(&ev.victim_id);
                        if player.player_id == Some(ev.victim_id) {
                            player.player_id = None;
                            let go_msg = ServerMsg::GameOver {
                                killer_id: ev.killer_id,
                                final_score: ev.final_score,
                            };
                            if let Ok(bytes) = encode_server_msg(&go_msg) {
                                let _ = player.ctrl_tx.send(bytes);
                            }
                        }
                    }
                }

                if players.is_empty() {
                    continue;
                }

                let tick = world.tick();

                // 1. Событийная рассылка `BaseLayout`: отправляем клиенту раскладку базы
                // только если её `layout_version` отличается от последней отправленной этому клиенту.
                // Кешируем сериализованные байты на время одного тика, чтобы не кодировать
                // одну и ту же базу заново для каждого подключённого клиента.
                let mut layout_bytes_cache: HashMap<PlayerId, Vec<u8>> = HashMap::new();
                for player in players.values_mut() {
                    if player.player_id.is_none() {
                        continue;
                    }
                    for base in world.bases() {
                        let sent_ver = player
                            .sent_layout_versions
                            .get(&base.player_id)
                            .copied()
                            .unwrap_or(0);
                        if sent_ver != base.layout_version {
                            let bytes = if let Some(cached) = layout_bytes_cache.get(&base.player_id)
                            {
                                Some(cached.clone())
                            } else if let Some(layout_msg) = world.base_layout(base.player_id)
                                && let Ok(encoded) = encode_server_msg(&layout_msg)
                            {
                                layout_bytes_cache.insert(base.player_id, encoded.clone());
                                Some(encoded)
                            } else {
                                None
                            };

                            if let Some(payload) = bytes {
                                // Отправляем через надёжный `ctrl_tx`: благодаря `biased;` в `writer`
                                // клиент гарантированно получит `BaseLayout` раньше `Snapshot`.
                                let _ = player.ctrl_tx.send(payload);
                                player
                                    .sent_layout_versions
                                    .insert(base.player_id, base.layout_version);
                            }
                        }
                    }
                }

                // 2. Регулярный `Snapshot` (20 Гц) через перезаписываемый `watch`-слот.
                let bases = world.base_snaps();
                let hp_updates = world.hp_updates();
                let projectiles = world.projectiles_snap();

                for player in players.values() {
                    let Some(pid) = player.player_id else {
                        continue;
                    };
                    let Some(self_state) = world.self_state(pid, &cfg) else {
                        continue;
                    };
                    let msg = ServerMsg::Snapshot {
                        tick,
                        last_ack_seq: world.last_ack_seq(pid),
                        self_state,
                        bases: bases.clone(),
                        hp_updates: hp_updates.clone(),
                        projectiles: projectiles.clone(),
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
                        // Если у этого соединения уже есть живая база, игнорируем повторный `Join`.
                        if players
                            .get(&conn_id)
                            .is_some_and(|p| p.player_id.is_some())
                        {
                            continue;
                        }
                        let player_id = world.spawn_player(&cfg);
                        let welcome = ServerMsg::Welcome {
                            player_id,
                            tick_rate_hz: cfg.tick_rate_hz,
                        };
                        if let Ok(bytes) = encode_server_msg(&welcome) {
                            let _ = ctrl_tx.send(bytes);
                        }
                        players.insert(
                            conn_id,
                            PlayerConn {
                                player_id: Some(player_id),
                                ctrl_tx,
                                snap_tx,
                                sent_layout_versions: HashMap::new(),
                                cmds_this_tick: 0,
                            },
                        );
                    }
                    RoomCmd::GameAction { conn_id, msg } => {
                        // Применяем команду, только если база игрока жива и не превышен лимит команд/тик.
                        if let Some(player) = players.get_mut(&conn_id)
                            && let Some(pid) = player.player_id
                            && player.cmds_this_tick < cfg.net.max_cmds_per_tick
                        {
                            player.cmds_this_tick += 1;
                            world.apply_command(pid, &msg, &cfg);
                        }
                    }
                    RoomCmd::Disconnect { conn_id } => {
                        if let Some(removed) = players.remove(&conn_id)
                            && let Some(pid) = removed.player_id
                        {
                            world.remove_player(pid);
                            // Очищаем запись об ушедшем игроке из таблиц версий остальных клиентов.
                            for other in players.values_mut() {
                                other.sent_layout_versions.remove(&pid);
                            }
                        }
                    }
                }
            }
        }
    }
}
