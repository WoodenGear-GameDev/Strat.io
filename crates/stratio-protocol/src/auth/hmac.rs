//! Подпись и проверка HMAC-SHA256 за постоянное время (`docs/network_and_meta.md` §3).

use hmac::{Hmac, Mac};
use sha2::Sha256;

/// Размер подписи HMAC-SHA256 в байтах.
pub const HMAC_SHA256_LEN: usize = 32;

type HmacSha256 = Hmac<Sha256>;

/// Вычисляет 32-байтную подпись HMAC-SHA256 для переданных данных.
pub fn sign_hmac_sha256(secret: &[u8], data: &[u8]) -> [u8; HMAC_SHA256_LEN] {
    // Для HMAC-SHA256 допускается ключ любой длины, поэтому new_from_slice не падает.
    let mut mac = HmacSha256::new_from_slice(secret).expect("HMAC принимает ключ любой длины");
    mac.update(data);
    let bytes = mac.finalize().into_bytes();

    let mut out = [0u8; HMAC_SHA256_LEN];
    out.copy_from_slice(&bytes);
    out
}

/// Проверяет подпись HMAC-SHA256 за постоянное время (защита от timing-атак).
pub fn verify_hmac_sha256(secret: &[u8], data: &[u8], expected_sig: &[u8]) -> bool {
    if expected_sig.len() != HMAC_SHA256_LEN {
        return false;
    }
    let mut mac = HmacSha256::new_from_slice(secret).expect("HMAC принимает ключ любой длины");
    mac.update(data);
    // Метод verify_slice внутри крейта hmac сравнивает байты за постоянное время.
    mac.verify_slice(expected_sig).is_ok()
}

/// Сравнивает два среза байтов за постоянное время (например, при проверке `INTERNAL_SECRET`).
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff: u8 = 0;
    for i in 0..a.len() {
        diff |= a[i] ^ b[i];
    }
    diff == 0
}
