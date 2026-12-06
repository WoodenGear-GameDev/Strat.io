-- Начальная схема базы данных Control Plane (stratio-meta).

-- Таблица учётных записей игроков.
-- COLLATE NOCASE обеспечивает уникальность и поиск никнейма без учёта регистра с сохранением исходного написания.
CREATE TABLE IF NOT EXISTS users (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    username TEXT NOT NULL UNIQUE COLLATE NOCASE,
    email TEXT UNIQUE,
    password_hash TEXT,
    telegram_id INTEGER UNIQUE,
    selected_skin_id INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL
);

-- История завершённых матчей для профиля игрока и аудита.
CREATE TABLE IF NOT EXISTS match_results (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    mode TEXT NOT NULL DEFAULT 'ffa',
    score INTEGER NOT NULL,
    kills INTEGER NOT NULL,
    buildings_destroyed INTEGER NOT NULL,
    survival_sec INTEGER NOT NULL,
    finished_at INTEGER NOT NULL
);

-- Агрегированная статистика игрока для быстрого построения лидербордов.
CREATE TABLE IF NOT EXISTS user_stats (
    user_id INTEGER PRIMARY KEY REFERENCES users(id) ON DELETE CASCADE,
    games_played INTEGER NOT NULL DEFAULT 0,
    best_score INTEGER NOT NULL DEFAULT 0,
    total_score INTEGER NOT NULL DEFAULT 0,
    total_kills INTEGER NOT NULL DEFAULT 0,
    total_buildings_destroyed INTEGER NOT NULL DEFAULT 0,
    total_survival_sec INTEGER NOT NULL DEFAULT 0
);

-- Индекс для выборки последних матчей пользователя (ORDER BY finished_at DESC, id DESC).
CREATE INDEX IF NOT EXISTS idx_match_results_user_recent
    ON match_results (user_id, finished_at DESC, id DESC);

-- Индексы для сортировки глобального лидерборда в user_stats.
CREATE INDEX IF NOT EXISTS idx_user_stats_best_score
    ON user_stats (best_score DESC);

CREATE INDEX IF NOT EXISTS idx_user_stats_total_score
    ON user_stats (total_score DESC);

CREATE INDEX IF NOT EXISTS idx_user_stats_total_kills
    ON user_stats (total_kills DESC);
