//! Внутренний HTTP-клиент игровой ноды к мета-серверу `stratio-meta`.
//! Опирается на docs/network_and_meta.md §4–§5:
//! - раз в `5` с отправляет `POST /internal/heartbeat` с текущим `players_online`;
//! - при `GameOver` или выходе авторизованного игрока отправляет `POST /internal/match-result`;
//! - все внутренние запросы подписываются заголовком `x-internal-secret` (`INTERNAL_SECRET`).

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use stratio_protocol::{HeartbeatPayload, INTERNAL_SECRET_HEADER, MatchResultPayload};

/// Дефолтный адрес локального мета-сервера `stratio-meta`.
pub const DEFAULT_META_SERVER_URL: &str = "http://127.0.0.1:8080";
/// Период отправки `POST /internal/heartbeat` (таймаут на стороне `stratio-meta` — `15` с).
const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(5);
/// Таймаут одного внутреннего HTTP-запроса к `stratio-meta`.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(4);

/// Клиент внутренних маршрутов `/internal/*` мета-сервера (дёшево клонируется через `Arc`).
#[derive(Clone)]
pub struct MetaClient {
    http: reqwest::Client,
    base_url: Arc<str>,
    internal_secret: Arc<str>,
}

impl MetaClient {
    /// Создаёт клиент с общим пулом соединений `reqwest` и фиксированным таймаутом.
    pub fn new(base_url: String, internal_secret: Arc<str>) -> Self {
        let trimmed = base_url.trim_end_matches('/').to_string();
        let http = reqwest::Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .build()
            .expect("не удалось инициализировать HTTP-клиент для stratio-meta");
        Self {
            http,
            base_url: Arc::from(trimmed),
            internal_secret,
        }
    }

    /// Запускает фоновую задачу `POST /internal/heartbeat` (первый пульс уходит сразу при старте).
    pub fn spawn_heartbeat(&self, players_online: Arc<AtomicU32>) {
        let client = self.clone();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(HEARTBEAT_INTERVAL);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut was_healthy = true;
            let url = format!("{}/internal/heartbeat", client.base_url);

            loop {
                ticker.tick().await;
                let payload = HeartbeatPayload {
                    players_online: players_online.load(Ordering::Relaxed),
                };
                let res = client
                    .http
                    .post(&url)
                    .header(INTERNAL_SECRET_HEADER, client.internal_secret.as_ref())
                    .json(&payload)
                    .send()
                    .await;

                match res {
                    Ok(resp) if resp.status().is_success() => {
                        if !was_healthy {
                            println!("stratio-game: связь heartbeat с stratio-meta восстановлена");
                            was_healthy = true;
                        }
                    }
                    Ok(resp) => {
                        if was_healthy {
                            eprintln!(
                                "[WARN] heartbeat в {url} отклонен со статусом {}",
                                resp.status()
                            );
                            was_healthy = false;
                        }
                    }
                    Err(err) => {
                        if was_healthy {
                            eprintln!("[WARN] не удалось отправить heartbeat в {url}: {err}");
                            was_healthy = false;
                        }
                    }
                }
            }
        });
    }

    /// Асинхронно отправляет итоги матча авторизованного игрока, не блокируя цикл тика `20` Гц.
    pub fn send_match_result(&self, payload: MatchResultPayload) {
        let client = self.clone();
        tokio::spawn(async move {
            let url = format!("{}/internal/match-result", client.base_url);
            match client
                .http
                .post(&url)
                .header(INTERNAL_SECRET_HEADER, client.internal_secret.as_ref())
                .json(&payload)
                .send()
                .await
            {
                Ok(resp) if resp.status().is_success() => {}
                Ok(resp) => {
                    eprintln!(
                        "[WARN] match-result (account_id={}) отклонен со статусом {}",
                        payload.account_id,
                        resp.status()
                    );
                }
                Err(err) => {
                    eprintln!(
                        "[WARN] не удалось отправить match-result (account_id={}): {err}",
                        payload.account_id
                    );
                }
            }
        });
    }
}
