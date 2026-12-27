# Живая карта текущего кода

> Обновляется на Шаге 4 каждого шага (`AGENTS.md` §3). Жёсткий лимит файла — **60 строк**.

## Точка входа
- Сервер игры: `cargo run -p stratio-game` → `http://127.0.0.1:8081` (`GET /health`, `GET /ws`; `DEV_BYPASS_AUTH` опционально).
- Мета-сервер: `cargo run -p stratio-meta` → `http://127.0.0.1:8080` (`GET /health`, `/api/auth/*`, `/api/join`, `/internal/heartbeat`).
- Клиент: `cd client && npm run dev` → `http://127.0.0.1:5173` (подключается к `stratio-game`; опционально `?name=P1&ws=...`).
- Гейт сборки: `node scripts/verify.mjs` (`cargo check --workspace` с `-D dead_code -D unused`, `wasm32`, `wasm-pack` + `tsify-next`, `tsc` + `vite build`).

## Сквозная цепочка исполнения
- Старт: `index.html` → `main.ts` (`ClientApp`, `mountStage`, `connectGameSocket`, `mountMinimap`, `mountHudPanel` поверх `HudBridge` `120` мс).
- Тик/кадр: ввод (`gesture`/`controls`) → `ClientApp` (`step_frame` за 1 вызов, предикт стройки + `pendingTp`) → `ws.ts` ↔ `stratio-game` (`ws.rs` → `loop_20hz.rs` Фаза 1 `command::apply_command` + `tick` `20` Гц → `visibility.rs` → `outbound.rs`) → `stage.ts` + `drones.ts` + `fx.ts` + `fog.ts` + `minimap.ts` (read-only) + `hud/index.ts`.

## Живые файлы в репозитории

| Файл | Зачем существует прямо сейчас |
| :--- | :--- |
| `rust-toolchain.toml`, `Cargo.toml`, `scripts/{verify,build-map}.mjs`, `scripts/map-template.html` | Тулчейн `stable` + `wasm32`, 7 крейтов, гейт сборки и генератор интерактивной карты (`docs/project-map.html`). |
| `.github/workflows/deploy.yml` | CI/CD автодеплой на VPS (`ubuntu-24.04`, `wasm-pack`, Vite, `stratio-game` → `/opt/stratio`). |
| `balance/{world,buildings,economy}.toml` | 3 кольца, щиты, гравитация, телепорт, обзор, 6 модулей × 3 ур., экономика. |
| `balance/{drones,combat,pve,ai}.toml` | 3 типа дронов, кольца, 3 режима Турели, бой, награды, Аттракторы, боты и директор. |
| `crates/stratio-types/src/lib.rs` | Общие `serde`-типы без `Net*` и конвертеров (`AxialCoord`, `Rhombus`, `SlotId`, `BuildingKind`, `DroneKind`, `DroneRole`, `TurretMode`, `WeaponType`, `RewardKind`, `OrderTarget`). |
| `crates/stratio-protocol/src/{lib,messages,snapshot,token}.rs` | `PROTOCOL_VERSION = 14`, `ClientMsg`/`ServerMsg` (`ServerMetrics` в `Pong`, `BaseOrder` с `seq`), `WorldSnapshot` (`base_target`), `join_token`. |
| `crates/stratio-room/src/{lib,visibility}.rs` | Общая комната без сети (`RoomCore`, `visibility`, `RoomSave`), переиспользуемая `stratio-game` и `stratio-wasm`. |
| `crates/stratio-core/src/{lib,types,arena,economy,vision,spatial,collisions}.rs` | Чистое ядро (0-cycle DAG): ID/координаты, кольца, `EconomyState`, туман, `SpatialGrid`, единые коллизии. |
| `crates/stratio-core/src/{command,tick}.rs` | Единая точка `apply_command`/`apply_room_action` (с Anti-MapHack) и оркестратор тика `20` Гц. |
| `crates/stratio-core/src/config.rs` | `BalanceConfig::embedded()` — вшивает и парсит все 7 `balance/*.toml`. |
| `crates/stratio-core/src/grid/{mod,axial,rhombus,welzl}.rs` | Аксиальная сетка `(q, r)`, 3 фиксированных ромба и окружность Вельцля по `open_hexes`. |
| `crates/stratio-core/src/building/{mod,model,costs,placement}.rs` | `BuildingKind`/`SlotId`/`Building`/`BaseGrid`, единые формулы цен `1.45^N`, правило общего ребра. |
| `crates/stratio-core/src/building/{actions,destruction}.rs` | `build`/`upgrade`/`sell`/`repair`, режимы Казармы/Турели, единый BFS-каскад и руины `3.0` с. |
| `crates/stratio-core/src/world/{mod,entities,state,spawn}.rs` | Сущности (`SquadState`, `Attractor`, `BaseShield`), контейнер `WorldState`/`PlayerBase`, спавн подсолнуха. |
| `crates/stratio-core/src/targeting/{mod,los}.rs` | Raycast LoS через препятствия, самооборона `<= 65` px и общие приоритеты целей. |
| `crates/stratio-core/src/drone/{mod,navigation,orders,spawner,steering}.rs` | Приказы (`Point`/`Entity`/`Attractor`), спавн Казарм, обход/пробитие преград и 2-ролевое руление. |
| `crates/stratio-core/src/movement/{mod,engine,push,teleport}.rs` | Полярный `BaseMove`, гравитация 3 колец, скольжение баз, выталкивание щитами, Гиперпрыжок. |
| `crates/stratio-core/src/combat/{mod,hitscan,melee,destroy}.rs` | Чистый `hitscan`, `melee` + отскок, разрушения и награды, `GameOver`. |
| `crates/stratio-core/src/pve/{mod,attractor,crystal,rewards}.rs` | Аттракторы с HP/телеграфом, золотые кристаллы, общие награды `75% / 25%`. |
| `crates/stratio-core/src/ai/{mod,director}.rs` | `AiState`, `collect_ai_commands` и директор заполнения комнаты (`35` участников). |
| `crates/stratio-core/src/ai/pvp_bot/{mod,memory,perception,power,budget,repair,barracks,placement,builder,missions,target_select,turrets,positioning,mobility}.rs` | PvP-боты: память, `BotView`, сила, бюджет, ремонт, Казармы, стройка, миссии, выбор цели + BFS, Турели, позиция, навигатор. |
| `crates/stratio-game/src/{main,outbound,ws,loop_20hz}.rs` | Игровая нода Axum/Tokio: `join_token`, буфер команд до Фазы 1, `20` Гц поверх `stratio-room`, `GameOver`. |
| `crates/stratio-meta/src/{main,db,auth,matchmaking}.rs` | Мета-сервер Axum/Tokio: SQLite `WAL`, `Argon2id` + cookie, `heartbeat` + `join_token` из `stratio-protocol`. |
| `crates/stratio-wasm/src/{lib,state,net,local_match,camera,hud_view,arena_view}.rs`, `views/{mod,dto,buildings}.rs` | WASM `ClientApp` + `LocalMatch` (оффлайн-мир `stratio-room`), двухслойный предикт, `tsify-next`, `Camera`. |
| `crates/stratio-wasm/src/{tools,tactics,smoothing}.rs` | `InteractionMode`, тактика, 60 FPS сглаживание (предвычисленные `mid_x/mid_y`, `dir_rad`). |
| `crates/stratio-wasm/src/input/{mod,gesture,controls}.rs` | `GestureTracker` (клик/пан/кисть/пинч), единый `controls.rs` (дабл-тапы + хоткеи). |
| `crates/stratio-sim/src/{main,metrics,report,profiler,jsonl}.rs` | Headless-симулятор: CLI, оверлей `balance/*.toml`, batch, `p50/p90`, `--compare`, `--profile`, `--jsonl`. |
| `client/{package.json,tsconfig.json,vite.config.ts,index.html}` | Сборка клиента (`pixi.js` v8, `vite`, `vite-plugin-pwa`, `typescript`), манифест + `version.json`, DOM-HUD. |
| `client/src/{main.ts,game.ts,pwa.ts,sw.ts,storage/local_world.ts,transport/{ws,local}.ts,styles/hud.css,hud/*}` | Старт WASM/PixiJS, PWA (`sw.ts`), локальный мир (IndexedDB), WS/local транспорт, `HudBridge` (`120` мс), DOM-HUD и `?dbg=1`. |
| `client/src/renderer/{stage,buildings,drones,fx,fog,minimap,palette,primitives}.ts` | Арена, 6 зданий, 3 дрона, FX + Аттракторы, туман, read-only миникарта, общие примитивы. |

## Текущий статус
- **Архитектурный рефакторинг (Волны 0–6) завершён:** 0-cycle DAG в `stratio-core`, чистый `stratio-protocol` v4 с общим `token.rs`, `tsify-next` кодген TS-типов, исправлены все 8 групп багов, `node scripts/verify.mjs` и `stratio-sim` smoke-тест зелёные.
- **Следующий этап:** пошаговый разбор отрефакторенных модулей (зоны ответственности, контракты, решения).
