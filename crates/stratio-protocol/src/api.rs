//! Контракты REST/внутреннего API между `stratio-meta`, `stratio-game` и клиентом.
//!
//! Крейт `stratio-protocol` не тянет `serde_json`, `sqlx` и другие тяжёлые зависимости,
//! поэтому все DTO здесь используют только `serde::{Serialize, Deserialize}`.

use serde::{Deserialize, Serialize};

/// Полезная нагрузка подписанного HMAC-SHA256 токена входа на игровую ноду (`join_token`).
///
/// Выдаётся `stratio-meta` при матчмейкинге и проверяется локально на `stratio-game`
/// без дополнительных сетевых запросов.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoinTokenPayload {
    /// Идентификатор игрока (учётная запись или гостевой идентификатор).
    pub player_id: String,
    /// Отображаемое имя игрока на арене.
    pub nickname: String,
    /// Идентификатор целевой комнаты/арены на игровой ноде.
    pub room_id: String,
    /// Время истечения токена (Unix timestamp в секундах).
    pub exp: i64,
}

/// Запрос периодического heartbeat от `stratio-game` к `stratio-meta` (`POST /internal/heartbeat`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeartbeatReq {
    /// Уникальный идентификатор игровой ноды (например, `node-1`).
    pub node_id: String,
    /// Публичный WebSocket-путь ноды за обратным прокси (например, `/ws/node-1`).
    pub ws_path: String,
    /// Текущее число подключённых игроков на ноде.
    pub players_count: u32,
    /// Текущее число активных комнат на ноде.
    pub rooms_count: u32,
}

/// Запрос клиента на подбор матча (`POST /api/matchmaking/join`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchmakingJoinReq {
    /// Желаемый никнейм (используется для гостевого входа, если клиент не авторизован).
    pub nickname: Option<String>,
    /// Предпочитаемый игровой режим (по умолчанию `ffa`).
    pub mode: Option<String>,
}

/// Ответ `stratio-meta` с адресом игровой ноды и подписанным токеном входа.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchmakingJoinRes {
    /// Публичный WebSocket URL для подключения клиента.
    pub ws_url: String,
    /// Подписанный `join_token` для передачи в `ClientMsg::Join`.
    pub join_token: String,
}

/// Внутренний запрос от `stratio-game` к `stratio-meta` для сохранения итогов матча (`POST /internal/match-result`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchResultReq {
    /// Идентификатор пользователя в БД `stratio-meta`.
    pub user_id: i64,
    /// Режим игры (например, `ffa`).
    pub mode: String,
    /// Итоговый счёт игрока за матч.
    pub score: i64,
    /// Количество уничтоженных вражеских Ядер/убийств.
    pub kills: i64,
    /// Количество уничтоженных вражеских модулей.
    pub buildings_destroyed: i64,
    /// Время выживания в матче (в секундах).
    pub survival_sec: i64,
}

/// Запрос регистрации нового аккаунта (`POST /api/auth/register`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegisterReq {
    /// Адрес электронной почты (нормализуется в нижний регистр на сервере).
    pub email: String,
    /// Уникальный никнейм игрока (2..=24 символа).
    pub username: String,
    /// Пароль в открытом виде (хэшируется Argon2 на сервере).
    pub password: String,
}

/// Запрос входа в существующий аккаунт (`POST /api/auth/login`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoginReq {
    /// Адрес электронной почты.
    pub email: String,
    /// Пароль пользователя.
    pub password: String,
}

/// Публичный профиль пользователя без конфиденциальных полей (email, password_hash).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PublicUser {
    /// Внутренний ID пользователя в SQLite.
    pub id: i64,
    /// Отображаемый никнейм.
    pub username: String,
    /// Идентификатор выбранного скина.
    pub selected_skin_id: i64,
    /// Время создания аккаунта (Unix timestamp в секундах).
    pub created_at: i64,
}

/// Ответ успешной аутентификации (`register` / `login`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthResponse {
    /// JWT-токен для заголовка `Authorization: Bearer <token>`.
    pub token: String,
    /// Публичные данные пользователя.
    pub user: PublicUser,
}

/// Агрегированная статистика пользователя из таблицы `user_stats`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserStatsRow {
    /// Общее число сыгранных матчей.
    pub games_played: i64,
    /// Лучший результат за один матч.
    pub best_score: i64,
    /// Суммарный счёт за все матчи.
    pub total_score: i64,
    /// Суммарное количество убийств.
    pub total_kills: i64,
    /// Суммарное количество разрушенных построек.
    pub total_buildings_destroyed: i64,
    /// Суммарное время выживания (в секундах).
    pub total_survival_sec: i64,
}

/// Запись об одном завершённом матче из таблицы `match_results`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchResultRow {
    /// Идентификатор записи матча.
    pub id: i64,
    /// Режим игры.
    pub mode: String,
    /// Набранный счёт.
    pub score: i64,
    /// Количество убийств.
    pub kills: i64,
    /// Количество разрушенных построек.
    pub buildings_destroyed: i64,
    /// Время выживания (в секундах).
    pub survival_sec: i64,
    /// Время завершения матча (Unix timestamp в секундах).
    pub finished_at: i64,
}

/// Полный ответ профиля игрока (`GET /api/auth/me` и `GET /api/users/{username}`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileResponse {
    /// Публичные данные аккаунта.
    pub user: PublicUser,
    /// Агрегированная статистика (может отсутствовать, если запись не найдена).
    pub stats: Option<UserStatsRow>,
    /// Последние завершённые матчи пользователя.
    pub recent_matches: Vec<MatchResultRow>,
}

/// Строка глобального рейтинга (`GET /api/leaderboard`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LeaderboardRow {
    /// Никнейм игрока.
    pub username: String,
    /// Выбранный скин.
    pub selected_skin_id: i64,
    /// Число сыгранных матчей.
    pub games_played: i64,
    /// Лучший счёт за матч.
    pub best_score: i64,
    /// Суммарный счёт.
    pub total_score: i64,
    /// Суммарное число убийств.
    pub total_kills: i64,
}
