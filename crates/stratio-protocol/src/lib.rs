//! Общие сетевые пакеты Stratio (`ClientMsg` / `ServerMsg`), снимки мира и контракт `join_token`.
//! Опирается на docs/network_and_meta.md §1–§2:
//! крейт не зависит от игровой логики (`stratio-core`), веб-сервера и БД — только типы проводов,
//! бинарный кодек `postcard` и подпись/проверка `JoinToken`.

mod messages;
mod snapshot;
#[cfg(not(target_arch = "wasm32"))]
mod token;

pub use messages::{
    ClientMsg, ErrorCode, LeaderboardEntry, NetBuildingKind, NetDroneKind, NetDroneRole,
    NetOrderTarget, NetRewardKind, NetSlot, NetStaticTargetRef, NetTurretMode, NetWeaponType,
    PROTOCOL_VERSION, ServerMsg, decode_client, decode_server, encode_client, encode_server,
};
pub use snapshot::{
    AttractorSnapshot, BaseSnapshot, BuildingSnapshot, CrystalSnapshot, DroneSnapshot, HitscanShot,
    MeleeHit, RedFogMarker, RepairSnapshot, RewardBurst, RuinSnapshot, ShieldSnapshot,
    TeleportSnapshot, WorldSnapshot,
};
#[cfg(not(target_arch = "wasm32"))]
pub use token::{
    HeartbeatPayload, INTERNAL_SECRET_HEADER, JoinTokenClaims, MatchResultPayload, sign_join_token,
    verify_join_token,
};
#[cfg(all(not(target_arch = "wasm32"), debug_assertions))]
pub use token::DEFAULT_DEV_SECRET;
