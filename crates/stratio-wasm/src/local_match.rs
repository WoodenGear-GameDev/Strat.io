//! Локальный оффлайн-матч поверх общего крейта `stratio-room` (0% дублирования с `stratio-game`).
//! Крутит тот же цикл `20` Гц, туман войны `visibility` и протокол `ClientMsg` ↔ `ServerMsg`,
//! плюс позволяет заморозить (`save_bytes`) и разморозить (`from_save`) мир на диске (IndexedDB).

use std::collections::VecDeque;

use stratio_core::BalanceConfig;
use stratio_core::spatial::QueryStamp;
use stratio_protocol::{ClientMsg, PROTOCOL_VERSION, ServerMetrics, ServerMsg};
use stratio_room::{LEADERBOARD_EVERY_TICKS, RoomCore, TICK_DT_SEC, visibility};
use wasm_bindgen::prelude::wasm_bindgen;

/// Авторитетная локальная игровая комната внутри WASM для 1 игрока и 34 PvP-ботов.
#[wasm_bindgen]
pub struct LocalMatch {
    room: RoomCore,
    player_id: u32,
    player_alive: bool,
    last_ack_seq: u32,
    pending_msgs: Vec<ClientMsg>,
    outgoing: VecDeque<Vec<u8>>,
}

#[wasm_bindgen]
impl LocalMatch {
    /// Создаёт новый локальный мир со случайным 64-битным сидом `(seed_hi << 32) | seed_lo`.
    pub fn new_world(seed_lo: u32, seed_hi: u32, nickname: &str) -> Self {
        let raw_seed = ((seed_hi as u64) << 32) | (seed_lo as u64);
        let match_seed = if raw_seed == 0 { 1 } else { raw_seed };
        let balance = BalanceConfig::embedded();
        let mut room = RoomCore::with_seed(balance, match_seed);
        let player_id = room
            .world
            .add_player(nickname.to_string(), &room.balance)
            .unwrap_or(1);
        // Сразу заполняем арену стартовыми ботами на 0-м тике, чтобы первый снапшот был живым.
        room.step_ai(TICK_DT_SEC);

        let mut local = Self {
            room,
            player_id,
            player_alive: true,
            last_ack_seq: 0,
            pending_msgs: Vec::new(),
            outgoing: VecDeque::new(),
        };
        local.enqueue_initial_sync();
        local
    }

    /// Размораживает локальный мир из сохранённого бинарника `postcard` (или возвращает `None`).
    /// Если база игрока жива — продолжает с того же места; если погибла — спавнит заново в этот же мир.
    pub fn from_save(bytes: &[u8], nickname: &str) -> Option<LocalMatch> {
        let balance = BalanceConfig::embedded();
        let (mut room, saved_player_id) = RoomCore::decode_save(bytes, balance).ok()?;
        let player_id = match saved_player_id {
            Some(id) if room.world.bases.contains_key(&id) => {
                if let Some(base) = room.world.bases.get_mut(&id) {
                    base.nickname = nickname.to_string();
                }
                id
            }
            _ => room
                .world
                .add_player(nickname.to_string(), &room.balance)?,
        };

        let mut local = Self {
            room,
            player_id,
            player_alive: true,
            last_ack_seq: 0,
            pending_msgs: Vec::new(),
            outgoing: VecDeque::new(),
        };
        local.enqueue_initial_sync();
        Some(local)
    }

    /// Замораживает мир и архетипы ботов в компактный бинарный буфер для записи в IndexedDB.
    pub fn save_bytes(&self) -> Vec<u8> {
        self.room
            .encode_save(self.player_alive.then_some(self.player_id))
            .unwrap_or_default()
    }

    /// Переспавнивает погибшего игрока в тот же развитый локальный мир (Кольцо 1).
    pub fn respawn(&mut self, nickname: &str) -> bool {
        if self.player_alive && self.room.world.bases.contains_key(&self.player_id) {
            return true;
        }
        let Some(new_id) = self
            .room
            .world
            .add_player(nickname.to_string(), &self.room.balance)
        else {
            return false;
        };
        self.player_id = new_id;
        self.player_alive = true;
        self.last_ack_seq = 0;
        self.pending_msgs.clear();
        self.outgoing.clear();
        self.enqueue_initial_sync();
        true
    }

    /// Принимает бинарный пакет `ClientMsg` из `ClientApp::take_outgoing()`.
    pub fn on_client_packet(&mut self, bytes: &[u8]) {
        let Ok(msg) = stratio_protocol::decode_client(bytes) else {
            return;
        };
        match msg {
            ClientMsg::Join { .. } => {}
            ClientMsg::Ping { client_ts_ms } => {
                let pong = ServerMsg::Pong {
                    client_ts_ms,
                    server_tick: self.room.world.tick,
                    server_tps: 20.0,
                    metrics: ServerMetrics {
                        bases: self.room.world.bases.len() as u16,
                        drones: self.room.world.drones.items.len() as u16,
                        clients: 1,
                        ..ServerMetrics::default()
                    },
                };
                self.push_server_msg(&pong);
            }
            other => self.pending_msgs.push(other),
        }
    }

    /// Выполняет один фиксированный тик `20` Гц и кладёт ответы (`Snapshot`, `GameOver`, `Leaderboard`) в очередь.
    pub fn step_tick(&mut self) {
        let pending = std::mem::take(&mut self.pending_msgs);
        if self.player_alive {
            for msg in pending {
                let (seq_opt, err_code) = self.room.apply_client_msg(self.player_id, msg);
                if let Some(seq) = seq_opt {
                    self.last_ack_seq = self.last_ack_seq.max(seq);
                    if let Some(code) = err_code {
                        self.push_server_msg(&ServerMsg::ActionError { seq, code });
                    }
                }
            }
        }

        self.room.step_ai(TICK_DT_SEC);
        self.room.step_world(TICK_DT_SEC);

        for ev in self.room.world.combat.take_game_overs() {
            if ev.player_id == self.player_id {
                self.player_alive = false;
                self.push_server_msg(&ServerMsg::GameOver {
                    score: ev.score,
                    survival_sec: ev.survival_sec,
                    kills: ev.kills,
                    buildings_destroyed: ev.buildings_destroyed,
                    killer_name: ev.killer_name,
                });
            }
        }

        if self.player_alive {
            self.enqueue_snapshot();
        }
        if self.room.world.tick % LEADERBOARD_EVERY_TICKS == 0 {
            self.enqueue_leaderboard();
        }
    }

    /// Забирает очередной готовый пакет `ServerMsg` для передачи в `ClientApp::on_server_packet()`.
    pub fn take_server_packet(&mut self) -> Option<Vec<u8>> {
        self.outgoing.pop_front()
    }
}

impl LocalMatch {
    fn enqueue_initial_sync(&mut self) {
        self.push_server_msg(&ServerMsg::Welcome {
            player_id: self.player_id,
            protocol_version: PROTOCOL_VERSION,
        });
        self.enqueue_snapshot();
        self.enqueue_leaderboard();
    }

    fn enqueue_snapshot(&mut self) {
        let global = visibility::collect_global_markers(&self.room.world, &self.room.balance);
        let mut stamp = QueryStamp::new();
        if let Some(snap) = visibility::build_player_snapshot(
            self.player_id,
            self.last_ack_seq,
            &self.room.world,
            &global,
            &mut stamp,
            &self.room.balance,
        ) {
            self.push_server_msg(&ServerMsg::Snapshot(snap));
        }
    }

    fn enqueue_leaderboard(&mut self) {
        let entries = visibility::build_match_leaderboard(&self.room.world);
        self.push_server_msg(&ServerMsg::MatchLeaderboard { entries });
    }

    fn push_server_msg(&mut self, msg: &ServerMsg) {
        if let Ok(bytes) = stratio_protocol::encode_server(msg) {
            self.outgoing.push_back(bytes);
        }
    }
}
