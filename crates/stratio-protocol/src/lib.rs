pub mod api;
pub mod config;

pub use config::{BalanceConfig, NetConfig};
use serde::{Deserialize, Serialize};

pub const PROTOCOL_VERSION: u32 = 1;

pub type PlayerId = u32;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ClientMsg {
    Join {
        protocol_version: u32,
        nickname: String,
    },
    MoveDot {
        seq: u32,
        target_x: f32,
        target_y: f32,
    },
    Ping {
        client_ms: u32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DotSnap {
    pub player_id: PlayerId,
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ServerMsg {
    Welcome {
        player_id: PlayerId,
        tick_rate_hz: u16,
    },
    Snapshot {
        tick: u32,
        last_ack_seq: u32,
        dots: Vec<DotSnap>,
    },
    Pong {
        client_ms: u32,
    },
}

pub fn encode_client_msg(msg: &ClientMsg) -> Result<Vec<u8>, postcard::Error> {
    postcard::to_allocvec(msg)
}

pub fn decode_client_msg(bytes: &[u8]) -> Result<ClientMsg, postcard::Error> {
    postcard::from_bytes(bytes)
}

pub fn encode_server_msg(msg: &ServerMsg) -> Result<Vec<u8>, postcard::Error> {
    postcard::to_allocvec(msg)
}

pub fn decode_server_msg(bytes: &[u8]) -> Result<ServerMsg, postcard::Error> {
    postcard::from_bytes(bytes)
}
