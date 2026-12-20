//! Общий контракт авторизации между `stratio-meta` и `stratio-game` (`docs/network_and_meta.md` §2).
//! Содержит структуры `JoinTokenClaims` / `HeartbeatPayload`, имя заголовка `INTERNAL_SECRET_HEADER`
//! и функции подписи/проверки JWT (`HS256`).

use jsonwebtoken::{Algorithm, DecodingKey, EncodingKey, Header, Validation};
use serde::{Deserialize, Serialize};

/// Имя HTTP-заголовка для межсерверной авторизации внутренних маршрутов (`/internal/*`).
pub const INTERNAL_SECRET_HEADER: &str = "x-internal-secret";

/// Общий временный dev-секрет для `stratio-meta` и `stratio-game` (только в debug-сборке).
#[cfg(debug_assertions)]
pub const DEFAULT_DEV_SECRET: &str = "stratio-dev-internal-secret";

/// Тело `POST /internal/heartbeat` от игровой ноды `stratio-game` к `stratio-meta`.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct HeartbeatPayload {
    pub players_online: u32,
}

/// Тело `POST /internal/match-result` от игровой ноды `stratio-game` к `stratio-meta`.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct MatchResultPayload {
    pub account_id: i64,
    pub score: i64,
    pub survival_sec: i64,
    pub kills: i64,
    pub buildings_destroyed: i64,
}

/// Полезная нагрузка подписанного JWT-токена `join_token`, который `stratio-meta` выдаёт клиенту,
/// а `stratio-game` проверяет при входе в комнату.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct JoinTokenClaims {
    pub account_id: Option<i64>,
    pub nickname: String,
    pub room_id: u32,
    pub exp: u64,
}

/// Подписывает `JoinTokenClaims` алгоритмом `HS256` с общим секретом `secret`.
pub fn sign_join_token(
    claims: &JoinTokenClaims,
    secret: &str,
) -> Result<String, jsonwebtoken::errors::Error> {
    jsonwebtoken::encode(
        &Header::new(Algorithm::HS256),
        claims,
        &EncodingKey::from_secret(secret.as_bytes()),
    )
}

/// Проверяет подпись и срок годности (`exp`) входящего `join_token`.
pub fn verify_join_token(
    token: &str,
    secret: &str,
) -> Result<JoinTokenClaims, jsonwebtoken::errors::Error> {
    let validation = Validation::new(Algorithm::HS256);
    let data = jsonwebtoken::decode::<JoinTokenClaims>(
        token,
        &DecodingKey::from_secret(secret.as_bytes()),
        &validation,
    )?;
    Ok(data.claims)
}
