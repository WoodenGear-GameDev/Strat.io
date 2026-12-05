# Stratio — Архитектура и технические контракты

Документ фиксирует стек, серверную топологию, структуру монорепозитория, сетевой протокол и границы модулей. Игровые правила и баланс описаны в отдельной спецификации механик; все числовые параметры хранятся в единой структуре `BalanceConfig`.

---

## 1. Технологический стек

- **Ядро и серверы (Rust):** фиксированная `stable`-версия и таргет `wasm32-unknown-unknown` в `rust-toolchain.toml`.
  - Сериализация: `serde` + `postcard` (бинарный формат, 1 WebSocket-фрейм = 1 сообщение).
  - Сеть и API: `tokio`, `axum` (REST + WebSocket).
  - БД: PostgreSQL через `sqlx` (исключительно в `stratio-meta`).
  - Сборка WASM: `wasm-pack --target web`. Для релизов — отдельный профиль `[profile.wasm-release]` (`opt-level = "s"`, `lto = true`, `codegen-units = 1`, `panic = "abort"`, `strip = true`). Для dev — `wasm-pack --dev` и `console_error_panic_hook` под `#[cfg(debug_assertions)]`.
- **Клиент (TypeScript):** `pnpm`, `Vite`, строгий `TypeScript` (`strict: true`, `noUncheckedIndexedAccess: true`), `PixiJS v8` (процедурный атлас + `ParticleContainer`), чистый DOM/CSS для HUD.
- **Скрипт проверки:** кроссплатформенный `scripts/verify.mjs` на Node.js.

---

## 2. Серверная топология (Control Plane + Data Plane)

Используется двухсерверная архитектура за обратным прокси (Caddy или Nginx), без брокеров сообщений, Redis и gRPC.

| Компонент | Роль | Доступ к БД | Зона ответственности |
| :--- | :--- | :---: | :--- |
| **`stratio-meta`** | Control Plane | PostgreSQL | Гостевые/аккаунт-сессии, профили, глобальный рейтинг, история матчей, реестр активных игровых нод в памяти, матчмейкинг, выдача подписанных `join_token`. |
| **`stratio-game`** | Data Plane | Нет | Авторитарная симуляция арен на `20 Гц`, бинарный `/ws`, Fog of War, боты/Ульи. Поднимается в 2+ экземплярах (`node-1`, `node-2`) в `docker-compose.yml`. |
| **Reverse Proxy** | Точка входа | Нет | `/` — статика `client/dist`; `/api/*` — `stratio-meta`; `/ws/{node_id}` — нужная нода `stratio-game`. |

### Межсервисное взаимодействие (`INTERNAL_SECRET`)

1. **Heartbeat:** `stratio-game` при старте и каждые `5` с отправляет `POST /internal/heartbeat` в `stratio-meta` (`node_id`, публичный WS-путь, число игроков, комнаты). При тишине дольше `15` с нода исключается из выдачи.
2. **Вход в матч:** клиент запрашивает `POST /api/matchmaking/join` у `stratio-meta`, получает `{ ws_url, join_token }`. Токен содержит `{ player_id, nickname, room_id, exp }` и подписан HMAC-SHA256.
3. **Валидация на игровой ноде:** клиент передаёт `join_token` в `ClientMsg::Join`. `stratio-game` проверяет подпись и `exp` локально без сетевых запросов.
4. **Итоги матча:** при `GameOver` игровая нода асинхронно отправляет `POST /internal/match-result` в `stratio-meta` (не блокируя тик `20 Гц`).
5. **Локальный режим разработки:** флаг `DEV_OPEN_AUTH=1` в `stratio-game` отключает проверку `join_token` и позволяет разрабатывать игровой цикл без поднятия `stratio-meta` и PostgreSQL.

### Будущие режимы поверх того же ядра (на старте не создаются)

- **Офлайн с ботами:** тот же скомпилированный `.wasm` (с подключённым `stratio-ai`) запускается вторым экземпляром в `Web Worker` на `20 Гц` и общается с основным потоком тем же `postcard`-протоколом через `postMessage`.
- **`stratio-sim`:** CLI-утилита для ускоренного безголового прогона баланса поверх `stratio-core` + `stratio-ai`.

---

## 3. Структура монорепозитория

```text
stratio/
├── AGENTS.md                        # Правила для ИИ-агентов
├── Cargo.toml                       # Cargo Workspace + [profile.wasm-release]
├── rust-toolchain.toml              # Фиксация версии Rust и wasm32-unknown-unknown
├── .gitignore                       # target/, node_modules/, client/src/wasm/, client/dist/
├── scripts/
│   └── verify.mjs                   # clippy -D warnings -> wasm-pack --dev -> tsc --noEmit
├── deploy/
│   └── docker-compose.yml           # postgres, stratio-meta, 2x stratio-game, caddy/nginx
├── docs/
│   ├── architecture.md              # Этот документ
│   ├── roadmap.md                   # План реализации
│   └── overview.md                  # Краткий авто-конспект модулей для команды
├── crates/
│   ├── stratio-protocol/
│   │   └── src/
│   │       ├── lib.rs               # PROTOCOL_VERSION, ClientMsg, ServerMsg (postcard)
│   │       ├── config.rs            # BalanceConfig (единый источник чисел в коде)
│   │       ├── hex.rs               # Flat-top гексы, 3 ромба, world<->slot, таблица соседства
│   │       └── api.rs               # DTO между stratio-meta и stratio-game + JoinTokenPayload
│   ├── stratio-core/
│   │   └── src/
│   │       ├── lib.rs               # Экспорт World, apply_command, step
│   │       ├── state.rs             # Плоские хранилища сущностей
│   │       ├── grid.rs              # Размещение, общее ребро, связность/каскад
│   │       ├── economy.rs           # Ресурсы, оверкап, стройка, апгрейд, ремонт, снос
│   │       ├── spatial.rs           # Равномерная сетка (uniform grid)
│   │       ├── combat.rs            # Казармы, дроны, отряды, турели, снаряды, щиты, гибель Ядра
│   │       ├── predict.rs           # Клиентская валидация, pending_cmds, сверка по last_ack_seq
│   │       └── pipeline.rs          # Тонкий оркестратор фиксированного тика (~40 строк)
│   ├── stratio-game/                # Data Plane: Axum /ws, 20 Гц, TCP_NODELAY, watch-канал, FoW
│   ├── stratio-meta/                # Control Plane: Axum REST, SQLx/PostgreSQL, реестр нод
│   ├── stratio-wasm/                # Клиентское ядро: FFI, декодер, интерполяция, камера, ввод, Vec<f32>
│   └── stratio-ai/                  # [Этап 4] 15 PvP-ботов (память 40 с, 7 профилей -> Vec<Action>)
└── client/
    ├── package.json                 # vite, typescript, pixi.js v8
    ├── tsconfig.json                # strict: true, noUncheckedIndexedAccess: true
    └── src/
        ├── wasm/                    # Генерируется wasm-pack (в .gitignore)
        ├── main.ts                  # init WASM + PixiJS + WS + rAF + режим ?mock=1
        ├── net.ts                   # Изолированный WebSocket (ArrayBuffer) + флаг ?lag=N
        ├── render/                  # PixiJS v8: атлас, слои, ParticleContainer, эффекты
        ├── input/                   # Проброс событий ПК и (позже) тач-адаптер
        └── hud/                     # DOM/CSS-интерфейс поверх канваса
```

---

## 4. Сетевой протокол и работа при высоком пинге

Используется **один WebSocket на клиента** (разделение на несколько WS запрещено из-за рассинхрона тика и конкуренции TCP-потоков). Частотное разделение делается логически внутри `ServerMsg`:

| Сообщение (`ServerMsg`) | Частота | Назначение |
| :--- | :---: | :--- |
| `Welcome` | 1 раз | `player_id`, `tick_rate_hz`. При несовпадении `PROTOCOL_VERSION` соединение закрывается. `BalanceConfig` по сети не передаётся (общий код). |
| `Snapshot` | `20 Гц` | Атомарный боевой срез: `tick`, `last_ack_seq`, `self_state`, позиции баз, `hp_updates` (только повреждённые/чинящиеся здания), квантованные массивы дронов, снарядов и орбов (`i16` координаты, `u8` угол и доля HP). |
| `BaseLayout` | По событию | Полный состав гексов/ромбов/руин конкретной базы. Отправляется игроку только при первом входе базы в обзор или изменении `layout_version: u32`. |
| `GlobalMeta` | `2–4 Гц` | *(Этап 4)* Миникарта, Топ-3, пятна «красного тумана», телеграфы Аттракторов, лидерборд. |
| `Pong` | Раз в `2` с | Ответ на `Ping { client_ms }` для измерения RTT и джиттера. |
| `GameOver` | По событию | Итоги матча; перезапуск возможен новым `ClientMsg::Join` без разрыва сокета. |

### Меры против высокого пинга и потерь пакетов поверх TCP

1. **`TCP_NODELAY = true`** на всех WebSocket-сокетах `stratio-game`.
2. **Защита от bufferbloat:** между циклом `20 Гц` и задачей отправки конкретного клиента стоит перезаписываемый слот (`tokio::sync::watch`). При забитом TCP-буфере новый снапшот перезаписывает устаревший вместо накопления очереди.
3. **Защита входа:** максимальный размер входящего WS-фрейма — `4 КБ`, максимум `16` команд от игрока за тик. Непрерывные действия на клиенте (drag-стройка) троттлятся до 1 команды за тик.
4. **Гибридный предикт в WASM (без полного rollback):**
   - Действия игрока с монотонным `seq` предсказываются локально через `stratio-core` (валидация гекса/ромба, мгновенный «призрак» стройки и списание ресурсов, локальный шаг движения базы с мягким сглаживанием, старт зарядки телепорта) и сверяются по `last_ack_seq`.
   - Дроны, снаряды, орбы и чужие базы не предсказываются, а отображаются через адаптивный буфер интерполяции (`1.5–2` тика, расширяется при росте джиттера).
5. **Изоляция транспорта:** работа с сокетом скрыта в `client/src/net.ts` (`send(bytes) / onBytes(bytes)`), что позволяет позже добавить WebTransport/WebRTC без изменений в ядре и рендере. В `net.ts` заложен URL-параметр `?lag=N` для искусственной задержки при тестировании.

---

## 5. Ключевые внутренние контракты

### 5.1 Геометрия `hex.rs` (общая для сервера, WASM и рендера)

- Ориентация: **flat-top гексы** со стороной `a` из `BalanceConfig`, аксиальные координаты `HexCoord { q: i8, r: i8 }`.
- Слот внутри гекса: `Slot::Full` (крупные модули) или `Slot::Rhombus(0 | 1 | 2)` (Генераторы по `1/3` гекса).
- Вершины гекса `V0..V5` под углами `0°, 60°, 120°, 180°, 240°, 300°` от центра `C`:
  - `Rhombus(0)`: `(C, V0, V1, V2)` — внешние грани к `(q+1, r)` и `(q, r+1)`.
  - `Rhombus(1)`: `(C, V2, V3, V4)` — внешние грани к `(q-1, r+1)` и `(q-1, r)`.
  - `Rhombus(2)`: `(C, V4, V5, V0)` — внешние грани к `(q, r-1)` и `(q+1, r-1)`.
- Правило общего ребра проверяется через константную таблицу соседства (`6` соседей для `Full`, `3 × 4` смежных элемента для `Rhombus`) без тригонометрии.

### 5.2 Граница `stratio-wasm` ↔ `client/`

- **Вход в `ClientApp` (TS → WASM):** `on_ws_bytes(bytes)`, `take_outgoing_bytes()`, `on_pointer_down/move/up(x, y, button)`, `on_wheel(delta)`, `on_key(code, down)`, `on_hud_action(action_code, arg)`, `tick_frame(now_ms, viewport_w, viewport_h)`.
- **Выход в PixiJS (WASM → TS):** плоские буферы `Vec<f32>` с фиксированным `stride` (указатель + длина), читаемые через свежий `Float32Array` на каждом кадре:
  - `camera_buf`: `[cam_x, cam_y, zoom]` (`stride = 3`).
  - `buildings_buf`: `[x, y, kind, slot_rot, level, owner_color, hp_pct, repair_pct, is_paused, is_ghost]` (`stride = 10`).
  - `drones_buf`: `[x, y, angle_rad, kind, owner_color, hp_pct]` (`stride = 6`).
  - `projectiles_buf`: `[x, y, angle_rad, owner_color]` (`stride = 4`).
  - `preview_buf`: `[x, y, kind, slot_rot, is_valid]` (`stride = 5`).
- **Выход в DOM-HUD:** метод `get_hud_state()`, вызываемый при `hud_dirty == true` (ограничение до `10 Гц`).

---

## 6. Карта делегирования на тиммейтов (изолированные зоны)

Критическое ядро (`stratio-protocol`, `stratio-core`, `stratio-game`, `stratio-wasm`) поддерживается централизованно. Другим двум разработчикам отдаются только листовые модули с жёстким правилом одной папки:

1. **`crates/stratio-meta` + `deploy/docker-compose.yml`:** REST API на Axum, миграции PostgreSQL, выдача HMAC `join_token`, реестр нод и конфиг обратного прокси по DTO из `stratio-protocol/src/api.rs`. Не пересекается с игровой симуляцией.
2. **`client/src/hud/`:** вся DOM/CSS вёрстка (ресурсы, тулбар, карточка здания, миникарта, лидерборд, экран `GameOver`, мобильный адаптив) поверх контракта `HudState` + `onHudAction`. Тестируется автономно через `?mock=1` без установки Rust.
3. **`client/src/render/`:** процедурный атлас PixiJS v8, визуальные эффекты (выстрелы, щиты, зарядка телепорта, телеграфы, маска тумана) поверх фиксированных `stride` в `Float32Array`. Тестируется через `?mock=1`.
4. **`client/src/input/touch.ts`:** перевод мобильных Pointer Events (свайп, щипок, блокировка драга за базой, подтверждение телепорта) в готовые методы `ClientApp`.
5. **`crates/stratio-ai/src/profiles/`** *(Этап 4)*: реализация 7 профилей поведения ботов поверх read-only среза обзора с возвратом `Vec<Action>`.