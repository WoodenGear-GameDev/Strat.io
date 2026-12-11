//! Бинарный токен входа `join_token`: `payload_bytes || signature (32 байта)`.
//! Опирается на `docs/network_and_meta.md` §3.

use serde::{Deserialize, Serialize};

use super::hmac::{sign_hmac_sha256, verify_hmac_sha256, HMAC_SHA256_LEN};

/// Минимальная рекомендуемая длина общего секрета `INTERNAL_SECRET` (32 байта).
pub const MIN_SECRET_LEN: usize = 32;

/// Полезная нагрузка токена входа, выпускаемого `stratio-meta` и проверяемого `stratio-game`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoinTokenPayload {
    /// Идентификатор аккаунта в SQLite (`accounts.id`).
    pub account_id: i64,
    /// Отображаемый ник игрока.
    pub nickname: String,
    /// Номер игровой комнаты (на старте всегда `0`).
    pub room_id: u16,
    /// Unix-время истечения токена в секундах (`now + 60`).
    pub exp: i64,
}

/// Ошибки кодирования и проверки `join_token`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JoinTokenError {
    /// Секрет короче минимальной длины (32 байта).
    SecretTooShort,
    /// Ошибка сериализации полезной нагрузки в `postcard`.
    EncodeFailed,
    /// Токен короче 33 байт (не хватает места на payload и подпись).
    MalformedLength,
    /// Подпись HMAC-SHA256 не совпала.
    InvalidSignature,
    /// Не удалось декодировать `payload` после проверки подписи.
    DecodeFailed,
    /// Срок действия токена истёк (`now_unix_sec > exp`).
    Expired,
}

/// Кодирует `payload` в `postcard` и дописывает в конец 32-байтную подпись HMAC-SHA256.
pub fn encode_join_token(
    payload: &JoinTokenPayload,
    secret: &[u8],
) -> Result<Vec<u8>, JoinTokenError> {
    if secret.len() < MIN_SECRET_LEN {
        return Err(JoinTokenError::SecretTooShort);
    }

    let mut buf = postcard::to_allocvec(payload).map_err(|_| JoinTokenError::EncodeFailed)?;
    let sig = sign_hmac_sha256(secret, &buf);
    buf.extend_from_slice(&sig);
    Ok(buf)
}

/// Проверяет подпись токена за постоянное время, затем декодирует `payload` и проверяет `exp`.
pub fn verify_and_decode_join_token(
    token_bytes: &[u8],
    secret: &[u8],
    now_unix_sec: i64,
) -> Result<JoinTokenPayload, JoinTokenError> {
    if secret.len() < MIN_SECRET_LEN {
        return Err(JoinTokenError::SecretTooShort);
    }
    if token_bytes.len() <= HMAC_SHA256_LEN {
        return Err(JoinTokenError::MalformedLength);
    }

    let split_at = token_bytes.len() - HMAC_SHA256_LEN;
    let payload_bytes = &token_bytes[..split_at];
    let signature = &token_bytes[split_at..];

    // Сначала проверяем подпись, и только потом парсим байты payload.
    if !verify_hmac_sha256(secret, payload_bytes, signature) {
        return Err(JoinTokenError::InvalidSignature);
    }

    let payload: JoinTokenPayload =
        postcard::from_bytes(payload_bytes).map_err(|_| JoinTokenError::DecodeFailed)?;

    if now_unix_sec > payload.exp {
        return Err(JoinTokenError::Expired);
    }

    Ok(payload)
}
