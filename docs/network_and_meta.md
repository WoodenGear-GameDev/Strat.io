# Сеть, авторизация, туман войны и `stratio-meta`

> [!NOTE]
> Этот документ описывает **целевую сетевую архитектуру и контракты** проекта, а не объём кода для первого коммита. Крейты `stratio-protocol`, `stratio-game`, `stratio-meta`, пакеты `ClientMsg`/`ServerMsg`, поля и HTTP-эндпоинты вводятся **инкрементально (Just-In-Time)** — строго в тот микрошаг, когда реализуется соответствующая фича (см. `AGENTS.md` и `docs/current_map.md`).

## 1. Протокол (`stratio-protocol`)
Транспорт игры — бинарный WebSocket, сериализация — `postcard`.

### Пакеты клиента (`ClientMsg`)
- **`Join`:** `protocol_version: u16` (текущая версия `PROTOCOL_VERSION = 12`), `join_token`. Первый обязательный пакет после открытия WS.
- **`Build` / `Upgrade` / `Repair` / `Sell` / `SetBuildingMode`:** модификация базы в дискретных координатах `(q, r)` + подслот `Full | Rhombus(0..=2)` (для `SetBuildingMode`: режим Турели `0..=2` либо тип дрона Казармы), с клиентским `seq` для сверки предикта стройки.
- **`SquadOrder`:** единая цель отряда (`Point(x, y)` или `Entity(id)`).
- **`SquadSetAutoReinforce(bool)`:** тумблер автоподкрепления.
- **`SquadRecallHome`:** сброс внешней цели и возврат всех дронов в патруль базы.
- **`BaseMove(x, y)` / `BaseTeleport(seq, x, y)` / `SetFocus(EntityId)`:** управление базой и ручным фокусом (`BaseTeleport` несёт `seq` для точного отката клиентского предикта при высоком пинге).
- **`Ping(client_ts_ms)`:** замер задержки (RTT) для отображения в панели `DBG`.

### Пакеты сервера (`ServerMsg`)
- **`Welcome`:** подтверждение входа, свой `account_id` (или гостевой идентификатор), начальные параметры мира. При несовпадении `protocol_version` — явный код отказа «нужно обновить страницу».
- **`Snapshot` (`20` Гц):** один понятный пакет через `postcard` с обычными полями (без 1-байтового квантования, без `BaseLayout`/`layout_version`/`layout_cache`/дельт HP/`GlobalMeta` в MVP):
  - номер тика, `last_ack_seq`, собственные ресурсы и состояние отряда;
  - видимые базы целиком (центр, радиус Вельцля, `nickname`, `color_id`, флаги щитов/двигателей/телепорта — причём целевые координаты телепорта `target` и вложенные ресурсы `*_invested` передаются **только для своей базы**, модули с `(q, r)` + `Full | Rhombus(0..=2)`, типом, уровнем, HP, режимом и руинами);
  - видимые дроны и Аттракторы (с HP и 20-секундными телеграфами);
  - базовая мета: глобальные маркеры **Топ-3**, пятна «красного тумана», **`intruder_ping`** (засветка высокотировых дронов во внутренних кольцах);
  - одноразовые боевые события: `HitscanShot { from_xy, to_xy, weapon_type, owner_color }` и `MeleeHit { drone_id, dir_u8 }` (для резкой клиентской анимации контактного удара).
- **`MatchLeaderboard` (`~1` Гц):** простой пакет лидерборда текущего матча (`nickname`, `color_id`, `score`, `kills`).
- **`GameOver` (разово):** `score`, `survival_sec`, `kills`, `buildings_destroyed`, `reason`.
- **`Pong(client_ts_ms, server_tick: u32, server_tps: f32, metrics: ServerMetrics)`:** ответ на `Ping` с точным серверным TPS и сводкой времени тика/нагрузки сервера за последнюю секунду (`tick_avg_ms`, `tick_max_ms`, `p1_ms`, `step_ms`, `snap_ms`, `bases`, `drones`, `clients`).
- **`ActionError(code)`:** короткий код отказа (не хватает Энергии, невалидный слот, кулдаун и т. п.) для обратной связи в UI.

### Игровая нода (`stratio-game`)
- **Фиксированный тик `20` Гц (`loop_20hz.rs`):** обычный цикл без scratch-буферов сериализации; команды живых игроков буферизуются и исполняются в Фазе 1 через единый `stratio_core::command::apply_command`.
- **Сброс устаревших кадров (`outbound.rs`, Drop-oldest):** исходящий слот WS хранит ровно один последний `Snapshot`. При просадке мобильного интернета старый кадр перезаписывается новым — память сервера не растёт, клиент не копит задержку.
- **Лимиты WS и комнаты:**
  - максимальный размер входящего WS-фрейма (1 параметр конфига, крупнее — обрыв соединения);
  - жёсткий лимит `max_players` на комнату (`balance/world.toml`): при заполнении `stratio-meta` возвращает честный статус «комната переполнена».
- **Обрыв соединения в MVP:** при закрытии WS база сразу удаляется из комнаты (для авторизованного аккаунта отправляется `POST /internal/match-result`). Grace-период реконнекта `30` с, лимит команд/тик, строгие регексы ников и `SIGTERM` drain вынесены в пост-MVP (`docs/roadmap.md`).
- **Healthcheck:** `GET /health` на `stratio-game` для мониторинга процесса и прокси.
- **Режим разработки (`DEV_BYPASS_AUTH`):** флаг через переменную окружения (выключен по умолчанию). Позволяет Dev 1 запускать `stratio-game` без `stratio-meta` для локального теста геймплея.

---

## 2. Подписанный `join_token`
`stratio-game` не ходит в SQLite и не опрашивает `stratio-meta` при подключении игрока. Оба сервиса делят секрет `INTERNAL_SECRET` (в переменных окружения):
- `stratio-meta` выпускает стандартный подписанный короткоживущий токен (`exp = now + 60` с) через общий модуль `stratio-protocol::token` (`jsonwebtoken`), без самописной бинарной сборки и дублирования структур между `stratio-meta` и `stratio-game`.
- Содержимое токена: `account_id` (или `None` для гостя), `nickname`, `room_id` (на старте `0`), `exp`.
- После успешного WS-рукопожатия активная сессия не зависит от `exp`.

---

## 3. Базовый серверный туман войны (`stratio-core/src/vision.rs` + `stratio-game/src/visibility/fog.rs`)
Скрытые объекты физически не сериализуются в `Snapshot` (Anti-MapHack), а команды `SquadOrderEntity`/`SetFocus` валидируют видимость цели:
- Расчёт обзора, глобальных маркеров и деградация скрытых целей (`degrade_hidden_squad_targets`) живут в едином `stratio_core::vision`, чтобы `stratio-game`, `stratio-sim` и `ai/pvp_bot/perception.rs` работали по одной правде.
- Для каждого игрока выполняется простая проверка попадания сущностей и боевых событий (`HitscanShot`, `MeleeHit`) в круги обзора игрока (Ядро, Узлы, бонус обзора от Турелей, малые круги дронов) — без `cell_stamp`, схлопывания ячеек и `layout_cache` (перенесены в пост-MVP).
- **Глобальные исключения прототипа:** позиции **Топ-3** лидеров и засветка высокотировых дронов во внутренних кольцах (**`intruder_ping`**) передаются в `Snapshot` независимо от тумана.
- *(Трек C)* PvP-боты получают вид через тот же фильтр.

---

## 4. `stratio-meta`: SQLite WAL, аккаунты, одна нода и лидерборды

### Схема SQLite (режим `WAL`)
1. **`accounts`:**
   - `id` (PK), `username` (UNIQUE, lowercase), `nickname`, `password_hash`;
   - денормализованные агрегаты: `best_score`, `best_survival_sec`, `total_score`, `total_kills`, `games_played`;
   - `created_at`, `last_seen_at`.
   - Индексы: `(best_score DESC)`, `(total_kills DESC)`, `(best_survival_sec DESC)`.
   - *(Без `is_guest`, `email`, `telegram_id` и скинов в MVP.)*
2. **`sessions`:**
   - `id` (PK), `account_id` (FK -> `accounts.id`), `token_hash` (UNIQUE), `expires_at`, `created_at`.
3. **`matches`:**
   - `id` (PK), `account_id` (FK -> `accounts.id`), `score`, `survival_sec`, `kills`, `buildings_destroyed`, `ended_at`.
   - Индекс: `(ended_at, score DESC)`.

### Аккаунты, гости без БД и хеширование паролей
- **Гости в MVP без БД:** гость играет сразу без записи в SQLite (ник живёт только в памяти игровой комнаты); при желании сохранять статистику и попадать в глобальный рейтинг — регистрирует обычный аккаунт (`POST /api/auth/register`). Гибридные гости в SQLite, их конвертация, IP rate-limit и крон-очистка вынесены в пост-MVP.
- **Сессии:** `HttpOnly` + `SameSite=Lax` cookie-сессии в таблице `sessions`.
- **Хеширование паролей (`Argon2id`):** стандартные параметры крейта, выполнение в `tokio::task::spawn_blocking` (без ручного тюнинга `16–19` МБ и собственного семафора; от спама в проде достаточно `limit_req` в Nginx).

### Одна нода на старте, лидерборды и HTTP API
- **Одна нода из конфига (`matchmaking/routes.rs`):** без динамического реестра нескольких нод — публичный `ws_url` единственной ноды задаётся переменной окружения (`GAME_WS_URL`). Фоновый `POST /internal/heartbeat` от `stratio-game` раз в `5` с обновляет в ОЗУ `players_online` и время жизни ноды (таймаут `15` с) для честной проверки `max_players` и статуса доступности.
- **Лидерборды (`leaderboard/`):** обычные индексные `SELECT` в SQLite (`all` читается из `accounts`; `day` / `week` — из `matches` за `24` ч / `7` дней) — без in-memory кеша Топ-50 и без отдельного `COUNT`-запроса позиции вне Топ-50.

**Публичные маршруты:**
- `GET /health` — проверка живости сервиса и SQLite.
- `POST /api/auth/register` — регистрация обычного аккаунта по `username` + пароль.
- `POST /api/auth/login` — вход и создание cookie-сессии.
- `POST /api/auth/logout` — отзыв текущей сессии.
- `GET /api/auth/me` — профиль, статистика, последние матчи. *(Отдельный публичный маршрут `GET /api/users/{username}` в MVP не входит.)*
- `POST /api/join` — проверка сессии (или выдача гостевого `join_token` по переданному нику без записи в БД), проверка доступности ноды и `max_players`, выпуск `join_token`.
- `GET /api/leaderboards` — `metric` (`best_score` / `total_kills` / `best_survival`) и `period` (`all` / `week` / `day`).

**Внутренние маршруты (закрыты во внешнем прокси, проверяют `INTERNAL_SECRET`):**
- `POST /internal/heartbeat` — раз в `5` с от `stratio-game` (`players_online`).
- `POST /internal/match-result` — после `GameOver` / выхода авторизованного игрока; в одной транзакции SQLite вставляет `matches` и обновляет агрегаты в `accounts`.

---

## 5. Деплой и конфигурация
- **Дефолтные локальные адреса:** `stratio-meta` — `127.0.0.1:8080`, `stratio-game` — `127.0.0.1:8081`.
- **Основные переменные окружения:**
  - `META_SERVER_ADDR` (`127.0.0.1:8080`), `DATABASE_URL` (`sqlite://stratio.db?mode=rwc`), `GAME_WS_URL` (публичный `wss://.../ws` или `ws://127.0.0.1:8081/ws`);
  - `GAME_NODE_ADDR` (`127.0.0.1:8081`), `INTERNAL_SECRET` (общий секрет), `DEV_BYPASS_AUTH` (выкл. по умолчанию).
- **Единый домен за Nginx / Caddy:** `/` — статика `client/` (с обязательным `brotli`/`gzip` для `.wasm`), `/api/*` -> `stratio-meta` (`limit_req` на auth-маршрутах от спама), `/ws` -> `stratio-game` (`proxy_buffering off`, `tcp_nodelay on`, длинный таймаут); `/internal/*` во внешнем прокси не публикуется.
- **CORS и cookie-сессии:** **запрещено** использовать `CorsLayer::permissive()` — он ломает `HttpOnly` cookie с `credentials: "include"`. В продакшене запросы идут same-origin через обратный прокси; в локальном dev при разных портах задаётся явный `AllowOrigin` + `allow_credentials(true)`.