# Живая карта текущего кода

> Обновляется на Шаге 4 каждого шага (`AGENTS.md` §3). Жёсткий лимит файла — **60 строк**.

## Точка входа
- Клиент: `cd client && npm run dev` → `http://127.0.0.1:5173` (онлайн-тест: `?dev=1&name=P1`).
- Сервер: `DEV_BYPASS_AUTH=1 cargo run -p stratio-game` → `http://127.0.0.1:8081` (`GET /health`, `GET /ws`).
- Гейт сборки: `node scripts/verify.mjs` (`cargo check --workspace`, `wasm32`, `wasm-pack`, `tsc` + `vite build`).

## Сквозная цепочка исполнения
- Старт: `index.html` → `main.ts` → `initWasm()` → `ClientApp` → `mountStage` (`stage.ts`) → `connectDevSocket` (`ws.ts` при `?dev=1`).
- Оффлайн/онлайн кадр: `pointer*` (`BrushState`, `PointerTracker`) / `key*` (`1–5`, `U`/`R`/`X`/`Esc`, `WASD`) → `ClientApp` (локальный предикт + `outbox`/`pending_cmds`) → `ws.ts` ↔ `stratio-game` (`ws.rs` → `loop_20hz.rs` `20` Гц → `outbound.rs` Drop-oldest) → `Snapshot` + replay предикта → `redrawBase`.

## Живые файлы в репозитории

| Файл | Зачем существует прямо сейчас |
| :--- | :--- |
| `rust-toolchain.toml`, `Cargo.toml`, `scripts/verify.mjs` | Тулчейн `stable` + `wasm32`, 4 крейта воркспейса, адаптивный гейт сборки. |
| `balance/world.toml` | `hex_size`, 3 кольца, обзор `455`, `camera_wasd_speed`, `max_players`, спираль спавна. |
| `balance/buildings.toml`, `balance/economy.toml` | 6 модулей × 3 уровня (`1.45`, `ruin_sec = 3.0`), старт, продажа `75%/50%`, ремонт. |
| `crates/stratio-protocol/{Cargo.toml,src/lib.rs}` | `ClientMsg`/`ServerMsg`, `WorldSnapshot`, `ErrorCode`, `postcard` (`encode_*`/`decode_*`). |
| `crates/stratio-core/{Cargo.toml,src/lib.rs}` | Чистое ядро (`building`, `config`, `economy`, `grid`, `world`) и `BalanceConfig`. |
| `crates/stratio-core/src/config/mod.rs` | `BalanceConfig::embedded()` — вшивает и парсит `balance/*.toml`. |
| `crates/stratio-core/src/economy/mod.rs` | `EconomyState` (Энергия до `energy_cap`, Эссенция), пассивный доход и `1.45^N`. |
| `crates/stratio-core/src/building/{mod.rs,model.rs}` | `BuildingKind`, `SlotId`, `Building`, `BaseGrid` (`ruins`, `apply_snapshot`, `rebuild_open_hexes`). |
| `crates/stratio-core/src/building/placement.rs` | `HEX_EDGES`, `adjacent_live_slots`, запрет Узла до Lv3, блокировка руинами, `can_place`. |
| `crates/stratio-core/src/building/upgrade.rs` | `build`, `can_upgrade`, `upgrade`, `sell` (с каскадом), `start_repair`, `step_repairs`. |
| `crates/stratio-core/src/building/cascade.rs` | BFS-каскад от Ядра (`collapse_disconnected`), `destroy_building` и `step_ruins`. |
| `crates/stratio-core/src/grid/{mod.rs,axial.rs}` | Аксиальная сетка `(q, r)`, `cube_round`, `core_hex_radius`, `insert_hex_disk`. |
| `crates/stratio-core/src/grid/rhombus.rs` | 3 фиксированных ромба `Rhombus(0..=2)`, вершины и `nearest_rhombus`. |
| `crates/stratio-core/src/grid/welzl.rs` | Минимальная окружность Вельцля по центрам `open_hexes` + `hex_size`. |
| `crates/stratio-core/src/world/{mod.rs,spawn.rs}` | Спираль подсолнуха Фогеля в Кольце 1 и выбор точки из Топ-3 свободных. |
| `crates/stratio-core/src/world/state.rs` | `WorldState` и `PlayerBase` (`add_player`, `remove_player`, `step_tick`). |
| `crates/stratio-game/{Cargo.toml,src/main.rs}` | Игровая нода Axum/Tokio: `GET /health`, `GET /ws` (лимит `4` КБ), `DEV_BYPASS_AUTH`. |
| `crates/stratio-game/src/outbound.rs` | Исходящие каналы игрока: `mpsc` (`Pong`/`ActionError`) + `watch` Drop-oldest (`Snapshot`). |
| `crates/stratio-game/src/loop_20hz.rs` | Цикл комнаты `20` Гц (`50` мс), обработка команд с точными `ErrorCode`, рассылка `Snapshot`. |
| `crates/stratio-game/src/ws.rs` | WS-сессия: таймаут `Join` (`5` с), синхронный `Welcome` до `select!`, `Disconnect`. |
| `crates/stratio-wasm/{Cargo.toml,src/lib.rs}` | `ClientApp` (`ActiveTool`, свайп, буфер `+1.5` гекса, онлайн-мост, `buildings()`). |
| `crates/stratio-wasm/src/net.rs` | `NetClient`: `pending_cmds` (replay по `last_ack_seq`), `VecDeque` `outbox`, `ActionError`, `on_disconnect`. |
| `crates/stratio-wasm/src/camera.rs` | Камера `База` вокруг `base_origin`: зум к курсору (`0.55..1.85`), пан, `clamp_to_vision`. |
| `crates/stratio-wasm/src/input/{mod.rs,brush.rs}` | Свайп-кисть `BrushState`: интерполяция `< R_hex / 2` и `processed_in_stroke`. |
| `crates/stratio-wasm/src/input/{pointer.rs,hotkeys.rs}` | `PointerEvent` (пороги `6/12` px, 1/2 пальца) и клавиатура ПК (`WASD`, `Space`/`Q`/`~`). |
| `client/{package.json,tsconfig.json,index.html}` | Сборка клиента (`pixi.js` v8, `vite`, `typescript`) и полноэкранный канвас. |
| `client/src/main.ts` | Инициализация WASM, `ClientApp`, `mountStage` и `connectDevSocket`. |
| `client/src/renderer/stage.ts` | Сцена PixiJS (`world`, кольца, `redrawBase`, цветное превью) и события к `ClientApp`. |
| `client/src/transport/ws.ts` | Бинарный WebSocket (`?dev=1`), выгрузка `outbox`, пинг `2` с, ошибки и `on_disconnect`. |

## Текущий статус
- **Этап A.4 завершён:** `stratio-protocol` (`postcard`), спираль подсолнуха и `WorldState`, игровая нода `stratio-game` `20` Гц (`GET /health`, `/ws`, Drop-oldest), `ws.ts` (`?dev=1`) и честный предикт стройки (`pending_cmds` + `last_ack_seq`).
- Следующий этап — **Этап A.5** (дроны 3 типов, режимы Казармы, полярное руление, 4 тактические кнопки и камера отряда).
