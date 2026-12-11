//! Control Plane: SQLite WAL, аккаунты и лидерборды (`docs/network_and_meta.md` §5, Шаг B.2).
//! Минимальный каркас для проверки сборки workspace на Шаге 0.1.

use stratio_protocol::auth::HMAC_SHA256_LEN;

fn main() {
    println!(
        "stratio-meta: каркас Шага 0.1 (hmac_len={})",
        HMAC_SHA256_LEN
    );
}
