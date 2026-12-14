# Живая карта текущего кода

> Обновляется на Шаге 4 каждого шага (`AGENTS.md` §3). Жёсткий лимит файла — **60 строк**.

## Точка входа
- Сервер игры: `cargo run -p stratio-game` → `http://127.0.0.1:8081` (`GET /health`, `GET /ws`; `DEV_BYPASS_AUTH` временно `true`).
- Мета-сервер: `cargo run -p stratio-meta` → `http://127.0.0.1:8080` (`GET /health`, `/api/auth/*`, `/api/join`, `/internal/heartbeat`).
- Клиент: `cd client && npm run dev` → `http://127.0.0.1:5173` (подключается к `stratio-game` сразу; опционально `?name=P1&ws=...`).
- Гейт сборки: `node scripts/verify.mjs` (`cargo check --workspace`, `wasm32`, `wasm-pack`, `tsc` + `vite build`).

## Сквозная цепочка исполнения
- Старт: `index.html` → `main.ts` (`ClientApp`, `mountStage`, `connectGameSocket`, `mountMinimap`, `mountHudPanel` поверх `HudBridge` `120` мс).
- Тик/кадр: ввод (`pointer*`/`double_tap`/`key*`/`TeleportConfirm`/ПКМ) → `ClientApp` (предикт стройки + `pendingTp`) → `ws.ts` ↔ `stratio-game` (`ws.rs` → `loop_20hz.rs` `20` Гц → `visibility/fog.rs` → `outbound.rs`) → `Snapshot`/`MatchLeaderboard`/`GameOver` → `stage.ts` + `drones.ts` + `fx.ts` + `fog.ts` + `minimap.ts` + `hud/index.ts`.

## Живые файлы в репозитории

| Файл | Зачем существует прямо сейчас |
| :--- | :--- |
| `rust-toolchain.toml`, `Cargo.toml`, `scripts/verify.mjs` | Тулчейн `stable` + `wasm32`, 5 крейтов воркспейса, адаптивный гейт сборки. |
| `.github/workflows/deploy.yml` | CI/CD автодеплой на VPS (`ubuntu-24.04`, `wasm-pack`, Vite, `stratio-game` → `/opt/stratio`). |
| `balance/{world,buildings,economy}.toml` | 3 кольца, щиты, гравитация, телепорт, обзор, 6 модулей × 3 ур., экономика. |
| `balance/{drones,combat,pve,ai}.toml` | 3 типа дронов, кольца, 3 режима Турели, бой, награды, Аттракторы, Улей, боты и директор. |
| `crates/stratio-protocol/{Cargo.toml,src/lib.rs}` | `ClientMsg`/`ServerMsg` (PvP, `AttractorSnapshot`, `MatchLeaderboard`, `GameOver`), `WorldSnapshot`, `postcard`. |
| `crates/stratio-core/{Cargo.toml,src/{lib,tick}.rs}` | Чистое ядро (`ai`, `attractor`, `building`, `combat`, `config`, `drone`, `economy`, `grid`, `movement`, `pve`, `world`) и оркестратор `tick.rs`. |
| `crates/stratio-core/src/config/mod.rs` | `BalanceConfig::embedded()` — вшивает и парсит все 7 `balance/*.toml`. |
| `crates/stratio-core/src/economy/mod.rs` | `EconomyState` (Энергия до `energy_cap`, Эссенция), пассивный доход и `1.45^N`. |
| `crates/stratio-core/src/building/{mod,model,placement}.rs` | `BuildingKind`, `SlotId`, `Building` (Казарма/Турель), `BaseGrid`, правило общего ребра. |
| `crates/stratio-core/src/building/{upgrade,cascade}.rs` | `build`/`upgrade`/`sell`/`repair`, режимы Казармы/Турели, BFS-каскад и руины `3.0` с. |
| `crates/stratio-core/src/grid/{mod,axial,rhombus,welzl}.rs` | Аксиальная сетка `(q, r)`, 3 фиксированных ромба и окружность Вельцля по `open_hexes`. |
| `crates/stratio-core/src/drone/{mod,model,state,spawner,steering}.rs` | `SquadState`/`DronesState`, спавн Казарм, полярное руление и поле давления колец. |
| `crates/stratio-core/src/movement/{mod,rings,engine}.rs` | `BaseMotion`, гравитация 3 колец, Движки (`set_base_move`, `step_base_movements`) и перенос патруля. |
| `crates/stratio-core/src/movement/{push,teleport}.rs` | Скольжение баз дисками (`40/50`), щиты (`+18`), Гиперпрыжок (`start_teleport`) и обзор. |
| `crates/stratio-core/src/combat/{mod,state,los,targeting}.rs` | `PlayerCombat`/`CombatState` (`BaseShield`), raycast LoS, самооборона `<= 65` px и приоритеты. |
| `crates/stratio-core/src/combat/{hitscan,melee,destroy}.rs` | `hitscan`, `melee` + отскок, разрушения, награды (вкл. Улей `5`/`120` через `pve`), `GameOver`. |
| `crates/stratio-core/src/pve/{mod,rewards}.rs` | `PveRewardPayout` и общая формула дележа прямых PvE-наград `75% / 25%` (`>= 15%`). |
| `crates/stratio-core/src/attractor/{mod,model,state,damage}.rs` | `AttractorState` + `Attractor` с HP/телеграфом, выбор кольца/точки, PvE-бой и награды. |
| `crates/stratio-core/src/ai/{mod,director,hive}.rs` | `AiState`, `collect_ai_commands`, директор (`15` участников, `3` Улья) и спавн/логика Улья. |
| `crates/stratio-core/src/ai/pvp_bot/{mod,perception,economy_ai,placement,builder,missions,turrets,mobility}.rs` | PvP-боты: `BotView`, фокус `Base`/`Squad`, резерв, стройка/`Sell`, 6 миссий, режимы Турелей, кайт/ТП. |
| `crates/stratio-core/src/world/{mod,command,spawn,state}.rs` | `GameCommand`, `RoomAction`, спираль подсолнуха и тонкий контейнер `WorldState`/`PlayerBase`. |
| `crates/stratio-game/{Cargo.toml,src/main.rs}` | Игровая нода Axum/Tokio: `GET /health`, `GET /ws` (`4` КБ), `DEV_BYPASS_AUTH`. |
| `crates/stratio-game/src/{outbound,ws,loop_20hz}.rs` | Drop-oldest, `Join`, цикл `20` Гц (+ TPS и Фаза 1 `AiState`), лидерборд и `GameOver`. |
| `crates/stratio-game/src/visibility/{mod,fog}.rs` | Серверный туман войны, `GlobalMarkers`, Топ-3/лидерборд (без Ульев), `intruder_ping`, Аттракторы. |
| `crates/stratio-meta/{Cargo.toml,src/{main,db,auth,matchmaking}.rs}` | Мета-сервер Axum/Tokio: SQLite `WAL`, `GET /health`, CORS, `Argon2id` + cookie, `heartbeat` + `join_token`. |
| `crates/stratio-wasm/{Cargo.toml,src/lib.rs}` | WASM-контроллер `ClientApp` (`step_frame`, `attractors_flat`, `serde-wasm-bindgen`). |
| `crates/stratio-wasm/src/{views,hud_view,arena_view}.rs` | `FrameView`/DTO, `UiState`/карточка, периметр `open_hexes`, связи Узлов, перегрев дронов. |
| `crates/stratio-wasm/src/{tools,tactics,smoothing}.rs` | `InteractionMode` (+`TeleportConfirm`), `ClientState`, 60 FPS сглаживание (курс, стволы, тряска). |
| `crates/stratio-wasm/src/{net,camera}.rs` | `NetClient` (`NetSession`, `TeleportState`, `MatchData` + Аттракторы) и `Camera`. |
| `crates/stratio-wasm/src/input/{mod,gesture,double_tap,hotkeys}.rs` | `GestureTracker` (клик/пан/кисть/пинч), тач-дабл-тап (`360` мс/`38` px) и `HeldMoveKeys`. |
| `crates/stratio-sim/{Cargo.toml,src/{main,metrics,report,profiler,jsonl}.rs}` | Headless-симулятор: CLI, оверлей `balance/*.toml`, batch, метрики, `p50/p90`, `--compare`, `--profile`, `--jsonl`. |
| `client/{package.json,tsconfig.json,index.html}` | Сборка клиента (`pixi.js` v8, `vite`, `typescript`), фон `#121316`, миникарта, DOM-HUD, `GameOver`. |
| `client/src/{main.ts,transport/ws.ts,styles/hud.css,hud/{bridge,index,stats,toolbar,tactical_bar,selection,leaderboard}.ts}` | Старт WASM/PixiJS, WS к `stratio-game`, стили B.1 (`hud.css`), `HudBridge` и модули DOM-HUD (`120` мс). |
| `client/src/renderer/{stage,buildings,drones,fx,fog,minimap,palette,types}.ts` | Арена (`100` px сетка, 3 кольца + `r_eq`), 6 зданий, 3 дрона, FX (+ Аттракторы), туман, миникарта. |

## Текущий статус
- **Трек A + Фазы 1–3 + Трек C (C.1–C.3d):** полный PvP-геймплей, явные FSM, feature-first `WorldState` (`tick.rs`), DOM-HUD, TPS, Аттракторы (`75%/25%`), 3 Улья (фикс `Shooter` + спавн в `hive.rs`), директор (`15`) и чистые PvP-боты (`BotView`, 6 миссий, Турели, кайт/ТП).
- **Этап B.1 + B.2.3:** модульный DOM-HUD (`hud.css`) поверх `HudBridge` и `stratio-meta` (`heartbeat` `15` с + `POST /api/join`).
