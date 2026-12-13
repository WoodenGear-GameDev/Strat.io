# Живая карта текущего кода

> Обновляется на Шаге 4 каждого шага (`AGENTS.md` §3). Жёсткий лимит файла — **60 строк**.

## Точка входа
- Клиент: `cd client && npm run dev` → `http://127.0.0.1:5173` (онлайн-тест: `?dev=1&name=P1`).
- Сервер: `DEV_BYPASS_AUTH=1 cargo run -p stratio-game` → `http://127.0.0.1:8081` (`GET /health`, `GET /ws`).
- Гейт сборки: `node scripts/verify.mjs` (`cargo check --workspace`, `wasm32`, `wasm-pack`, `tsc` + `vite build`).

## Сквозная цепочка исполнения
- Старт: `index.html` → `main.ts` (4 кнопки + мини-панель Казармы) → `initWasm()` → `ClientApp` → `mountStage` (`stage.ts`) → `connectDevSocket` (`ws.ts` при `?dev=1`).
- Кадр/сеть: `pointer*`/`double_tap`/`key*` → `ClientApp` (`tools`/`squad`/`camera`/`net`) → `ws.ts` ↔ `stratio-game` (`ws.rs` → `loop_20hz.rs` `20` Гц → `outbound.rs`) → `Snapshot` + replay → `redrawBase` + `drones.ts` (дроны, полярная дуга, ретикл).

## Живые файлы в репозитории

| Файл | Зачем существует прямо сейчас |
| :--- | :--- |
| `rust-toolchain.toml`, `Cargo.toml`, `scripts/verify.mjs` | Тулчейн `stable` + `wasm32`, 4 крейта воркспейса, адаптивный гейт сборки. |
| `balance/world.toml` | `hex_size`, 3 кольца, обзор `455`, `camera_wasd_speed`, `max_players`, спираль спавна. |
| `balance/{buildings,economy,drones}.toml` | 6 модулей × 3 ур. (Казарма `supply` `3/4/6`), экономика, 3 типа дронов и давление колец. |
| `crates/stratio-protocol/{Cargo.toml,src/lib.rs}` | `ClientMsg`/`ServerMsg` (стройка, Казарма, отряд), `WorldSnapshot`, `DroneSnapshot`, `postcard`. |
| `crates/stratio-core/{Cargo.toml,src/lib.rs}` | Чистое ядро (`building`, `config`, `drone`, `economy`, `grid`, `world`) и `BalanceConfig`. |
| `crates/stratio-core/src/config/mod.rs` | `BalanceConfig::embedded()` — вшивает и парсит `balance/*.toml`. |
| `crates/stratio-core/src/economy/mod.rs` | `EconomyState` (Энергия до `energy_cap`, Эссенция), пассивный доход и `1.45^N`. |
| `crates/stratio-core/src/building/{mod.rs,model.rs}` | `BuildingKind`, `SlotId`, `Building` (поля Казармы), `BaseGrid` (`ruins`, `apply_snapshot`). |
| `crates/stratio-core/src/building/placement.rs` | `HEX_EDGES`, `adjacent_live_slots`, запрет Узла до Lv3, блокировка руинами, `can_place`. |
| `crates/stratio-core/src/building/upgrade.rs` | `build`, `upgrade`, `sell` (с каскадом), `start_repair`, `step_repairs`, `set_barracks_mode`. |
| `crates/stratio-core/src/building/cascade.rs` | BFS-каскад от Ядра (`collapse_disconnected`), `destroy_building` и `step_ruins`. |
| `crates/stratio-core/src/drone/{mod.rs,model.rs}` | `DroneKind` (Рейдер/Стрелок/Титан), `DroneRole` (Гарнизон/Отряд), `SquadTarget`, `Drone`. |
| `crates/stratio-core/src/drone/spawner.rs` | Спавн дронов по локальному `supply` Казармы, паузе, Энергии и `auto_reinforce`. |
| `crates/stratio-core/src/drone/steering.rs` | Полярное руление, орбита, гарнизон, `R_dock`, разталкивание и давление колец по `hq_level`. |
| `crates/stratio-core/src/grid/{mod.rs,axial.rs}` | Аксиальная сетка `(q, r)`, `cube_round`, `core_hex_radius`, `insert_hex_disk`. |
| `crates/stratio-core/src/grid/{rhombus.rs,welzl.rs}` | 3 фиксированных ромба `Rhombus(0..=2)` и окружность Вельцля по `open_hexes`. |
| `crates/stratio-core/src/world/{mod.rs,spawn.rs}` | Спираль подсолнуха Фогеля в Кольце 1 и выбор точки из Топ-3 свободных. |
| `crates/stratio-core/src/world/state.rs` | `WorldState`, `PlayerBase` (`auto_reinforce`, `squad_target`), дроны и `step_tick`. |
| `crates/stratio-game/{Cargo.toml,src/main.rs}` | Игровая нода Axum/Tokio: `GET /health`, `GET /ws` (лимит `4` КБ), `DEV_BYPASS_AUTH`. |
| `crates/stratio-game/src/{outbound.rs,ws.rs}` | `mpsc` + `watch` Drop-oldest, таймаут `Join` (`5` с), синхронный `Welcome`, `Disconnect`. |
| `crates/stratio-game/src/loop_20hz.rs` | Цикл комнаты `20` Гц: стройка, Казарма, приказы отряду, рассылка `WorldSnapshot`. |
| `crates/stratio-wasm/{Cargo.toml,src/lib.rs}` | Тонкий фасад `ClientApp` для JS/TS (связывает `views`, `tools`, `squad`, `camera`, `net`). |
| `crates/stratio-wasm/src/{views.rs,tools.rs}` | `#[wasm_bindgen]` DTO/упаковка для PixiJS и `ActiveTool` (буфер `+1.5` гекса, умный ромб). |
| `crates/stratio-wasm/src/squad.rs` | `SquadState`: оффлайн-дроны, приказы отряду, `R_dock`, круги обзора и выделение Казармы. |
| `crates/stratio-wasm/src/net.rs` | `NetClient`: `pending_cmds` (replay), `VecDeque` `outbox`, `drones`, `ActionError`. |
| `crates/stratio-wasm/src/camera.rs` | Контексты `База`/`Дроны`, зум к курсору, `follow_target` (`deadzone 22` px), `allowVisionClamp`. |
| `crates/stratio-wasm/src/input/{mod.rs,brush.rs,double_tap.rs}` | Свайп-кисть (`< R_hex / 2`) и детектор тач-дабл-тапа (`260` мс / `28` CSS-px). |
| `crates/stratio-wasm/src/input/{pointer.rs,hotkeys.rs}` | `PointerEvent` (`6/12` px, 1/2 пальца) и хоткеи (`WASD`, `Q`/`E`/`Tab`/`Space`/`F`/`H`). |
| `client/{package.json,tsconfig.json,index.html}` | Сборка клиента (`pixi.js` v8, `vite`, `typescript`), канвас и 4 тактические кнопки внизу. |
| `client/src/main.ts` | Инициализация WASM, `ClientApp`, `mountStage`, `ws.ts` и троттлинг панели кнопок (`120` мс). |
| `client/src/renderer/{stage.ts,drones.ts}` | Сцена PixiJS (`redrawBase`, hover), дроны 3 форм + полоски HP, полярная дуга и ретикл. |
| `client/src/transport/ws.ts` | Бинарный WebSocket (`?dev=1`), выгрузка `outbox`, пинг `2` с, ошибки и `on_disconnect`. |

## Текущий статус
- **Этап A.5 завершён:** дроны 3 типов (`balance/drones.toml`), пауза и выбор дрона в Казарме (`supply 3/4/6`), полярное руление, давление колец по `hq_level`, 4 тактические кнопки, камера `Дроны` (`deadzone 22` px, `allowVisionClamp`), тач-дабл-тап, рендер дронов/дуги/ретикла и декомпозиция `stratio-wasm`.
- Следующий этап — **Этап A.6** (`hitscan` + 3 режима Турели, контактный отскок, Движки, гравитация колец, щиты, Гиперпрыжок, смерть Ядра и туман войны).
