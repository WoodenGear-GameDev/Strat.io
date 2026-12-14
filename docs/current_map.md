# Живая карта текущего кода

> Обновляется на Шаге 4 каждого шага (`AGENTS.md` §3). Жёсткий лимит файла — **60 строк**.

## Точка входа
- Клиент: `cd client && npm run dev` → `http://127.0.0.1:5173` (онлайн-тест: `?dev=1&name=P1`, мок HUD: `?mock=1`).
- Сервер игры: `DEV_BYPASS_AUTH=1 cargo run -p stratio-game` → `http://127.0.0.1:8081` (`GET /health`, `GET /ws`).
- Мета-сервер: `cargo run -p stratio-meta` → `http://127.0.0.1:8080` (`GET /health`).
- Гейт сборки: `node scripts/verify.mjs` (`cargo check --workspace`, `wasm32`, `wasm-pack`, `tsc` + `vite build`).

## Сквозная цепочка исполнения
- Старт: `index.html` → `main.ts` (4 кнопки + мини-панель Казармы; или `?mock=1` `startMockTransport()` + `mountHud()`) → `initWasm()` → `ClientApp` → `mountStage` (`stage.ts`) → `connectDevSocket` (`ws.ts`).
- Кадр/сеть: `pointer*`/`double_tap`/`key*` → `ClientApp` (`tools`/`squad`/`camera`/`net`) → `ws.ts` ↔ `stratio-game` (`ws.rs` → `loop_20hz.rs` `20` Гц → `outbound.rs`) → `Snapshot` + replay → `redrawBase` + `drones.ts` (дроны, полярная дуга, ретикл).

## Живые файлы в репозитории

| Файл | Зачем существует прямо сейчас |
| :--- | :--- |
| `rust-toolchain.toml`, `Cargo.toml`, `scripts/verify.mjs` | Тулчейн `stable` + `wasm32`, 5 крейтов воркспейса, адаптивный гейт сборки. |
| `balance/world.toml` | `hex_size`, 3 кольца, обзор `455`, `camera_wasd_speed`, `max_players`, спираль спавна. |
| `balance/{buildings,economy,drones}.toml` | 6 модулей × 3 ур. (Казарма `supply` `3/4/6`), экономика, 3 типа дронов и давление колец. |
| `crates/stratio-protocol/{Cargo.toml,src/lib.rs}` | `ClientMsg`/`ServerMsg` (стройка, Казарма, отряд), `WorldSnapshot`, `DroneSnapshot`, `postcard`. |
| `crates/stratio-core/{Cargo.toml,src/lib.rs}` | Чистое ядро (`building`, `config`, `drone`, `economy`, `grid`, `world`) и `BalanceConfig`. |
| `crates/stratio-core/src/{config/mod.rs,economy/mod.rs}` | `BalanceConfig::embedded()` (`balance/*.toml`) и `EconomyState` (Энергия, Эссенция, `1.45^N`). |
| `crates/stratio-core/src/building/{mod,model,placement}.rs` | `BuildingKind`, `SlotId`, `BaseGrid`, `HEX_EDGES`, запрет Узла до Lv3, `can_place`. |
| `crates/stratio-core/src/building/{upgrade,cascade}.rs` | `build`/`upgrade`/`sell`/`repair`, `set_barracks_mode`, BFS-каскад и `step_ruins`. |
| `crates/stratio-core/src/drone/{mod,model,spawner,steering}.rs` | 3 типа дронов, гарнизон/отряд, спавн по `supply` Казармы, полярное руление и давление колец. |
| `crates/stratio-core/src/grid/{mod,axial,rhombus,welzl}.rs` | Аксиальная сетка `(q, r)`, 3 ромба `Rhombus(0..=2)` и окружность Вельцля по `open_hexes`. |
| `crates/stratio-core/src/world/{mod,spawn,state}.rs` | Спираль подсолнуха Фогеля в Кольце 1, `WorldState`, `PlayerBase`, дроны и `step_tick`. |
| `crates/stratio-game/{Cargo.toml,src/main.rs}` | Игровая нода Axum/Tokio: `GET /health`, `GET /ws` (лимит `4` КБ), `DEV_BYPASS_AUTH`. |
| `crates/stratio-game/src/{outbound,ws,loop_20hz}.rs` | `mpsc` + `watch` Drop-oldest, таймаут `Join`, цикл `20` Гц и рассылка `WorldSnapshot`. |
| `crates/stratio-meta/{Cargo.toml,src/{main,db}.rs}` | Мета-сервер Axum/Tokio: SQLite `WAL` (`accounts`, `sessions` при старте) и `GET /health`. |
| `crates/stratio-wasm/{Cargo.toml,src/lib.rs}` | Тонкий фасад `ClientApp` для JS/TS (связывает `views`, `tools`, `squad`, `camera`, `net`). |
| `crates/stratio-wasm/src/{views,tools,squad,net,camera}.rs` | `#[wasm_bindgen]` DTO, `ActiveTool`, `SquadState`, `NetClient`, камеры `База`/`Дроны`. |
| `crates/stratio-wasm/src/input/{mod,brush,double_tap,pointer,hotkeys}.rs` | Свайп-кисть, тач-дабл-тап, `PointerEvent` (1/2 пальца) и хоткеи ПК. |
| `client/{package.json,tsconfig.json,index.html}` | Сборка клиента (`pixi.js` v8, `vite`, `typescript`), канвас и 4 тактические кнопки внизу. |
| `client/src/{main.ts,styles/hud.css}` | Старт (`?mock=1` или WASM + `stage.ts` + `ws.ts`) и стили DOM-HUD из прототипа. |
| `client/src/hud/{bridge,index,stats,toolbar,tactical_bar,selection,leaderboard}.ts` | Контракт `HudBridge` и виджеты HUD поверх него (`stats`, `DBG`, тулбар, 4 кнопки, карточка, топ-5). |
| `client/src/renderer/{stage,drones}.ts` | Сцена PixiJS (`redrawBase`, hover), дроны 3 форм + полоски HP, полярная дуга и ретикл. |
| `client/src/transport/{ws,mock}.ts` | Бинарный WebSocket (`?dev=1`, `outbox`, `ping`) и автономный `?mock=1` транспорт для HUD. |

## Текущий статус
- **Этап A.5 завершён:** дроны 3 типов (`balance/drones.toml`), Казарма, полярное руление, давление колец, 4 тактические кнопки, камера `Дроны`, тач-дабл-тап и рендер дронов.
- **Этап B.1 (B.1.1–B.1.6) завершён:** готовы `HudBridge`, `?mock=1`, `stats`, `toolbar`, `tactical_bar`, `selection`, `leaderboard` и `hud.css`.
- **Этап B.2.1 завершён:** `stratio-meta` (подключение SQLite `WAL`, создание `accounts`/`sessions` при старте, `GET /health`).
- Следующие шаги — **Этап B.2.2** (запись/чтение БД и auth-роуты) и **Этап A.6** (Турель, `hitscan`, Движки, Гиперпрыжок, смерть Ядра).
