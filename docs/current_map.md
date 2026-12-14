# Живая карта текущего кода

> Обновляется на Шаге 4 каждого шага (`AGENTS.md` §3). Жёсткий лимит файла — **60 строк**.

## Точка входа
- Сервер: `cargo run -p stratio-game` → `http://127.0.0.1:8081` (`GET /health`, `GET /ws`; `DEV_BYPASS_AUTH` временно `true`).
- Клиент: `cd client && npm run dev` → `http://127.0.0.1:5173` (подключается к `stratio-game` сразу; опционально `?name=P1&ws=...`).
- Гейт сборки: `node scripts/verify.mjs` (`cargo check --workspace`, `wasm32`, `wasm-pack`, `tsc` + `vite build`).

## Сквозная цепочка исполнения
- Старт: `index.html` → `main.ts` (`ClientApp`, `mountStage`, `connectGameSocket`, `mountMinimap`, `mountHudPanel` поверх `HudBridge` `120` мс).
- Тик/кадр: ввод (`pointer*`/`double_tap`/`key*`/`TeleportConfirm`/ПКМ) → `ClientApp` (предикт стройки + `pendingTp`) → `ws.ts` ↔ `stratio-game` (`ws.rs` → `loop_20hz.rs` `20` Гц → `visibility/fog.rs` → `outbound.rs`) → `Snapshot`/`MatchLeaderboard`/`GameOver` → `stage.ts` + `drones.ts` + `fx.ts` + `fog.ts` + `minimap.ts` + `hud/panel.ts`.

## Живые файлы в репозитории

| Файл | Зачем существует прямо сейчас |
| :--- | :--- |
| `rust-toolchain.toml`, `Cargo.toml`, `scripts/verify.mjs` | Тулчейн `stable` + `wasm32`, 4 крейта воркспейса, адаптивный гейт сборки. |
| `.github/workflows/deploy.yml` | CI/CD автодеплой на VPS (`ubuntu-24.04`, `wasm-pack`, Vite, `stratio-game` → `/opt/stratio`). |
| `balance/{world,buildings,economy}.toml` | 3 кольца, щиты, гравитация, телепорт, обзор, 6 модулей × 3 ур., экономика. |
| `balance/{drones,combat,pve,ai}.toml` | 3 типа дронов, кольца, 3 режима Турели, бой, награды, Аттракторы, Улей, боты и директор. |
| `crates/stratio-protocol/{Cargo.toml,src/lib.rs}` | `ClientMsg`/`ServerMsg` (PvP, `AttractorSnapshot`, `MatchLeaderboard`, `GameOver`), `WorldSnapshot`, `postcard`. |
| `crates/stratio-core/{Cargo.toml,src/lib.rs}` | Чистое ядро (`ai`, `attractor`, `building`, `combat`, `config`, `drone`, `economy`, `grid`, `movement`, `pve`, `world`). |
| `crates/stratio-core/src/config/mod.rs` | `BalanceConfig::embedded()` — вшивает и парсит все 7 `balance/*.toml`. |
| `crates/stratio-core/src/economy/mod.rs` | `EconomyState` (Энергия до `energy_cap`, Эссенция), пассивный доход и `1.45^N`. |
| `crates/stratio-core/src/building/{mod,model,placement}.rs` | `BuildingKind`, `SlotId`, `Building` (Казарма/Турель), `BaseGrid`, правило общего ребра. |
| `crates/stratio-core/src/building/{upgrade,cascade}.rs` | `build`/`upgrade`/`sell`/`repair`, режимы Казармы/Турели, BFS-каскад и руины `3.0` с. |
| `crates/stratio-core/src/grid/{mod,axial,rhombus,welzl}.rs` | Аксиальная сетка `(q, r)`, 3 фиксированных ромба и окружность Вельцля по `open_hexes`. |
| `crates/stratio-core/src/drone/{mod,model,spawner,steering}.rs` | 3 типа дронов, спавн по `supply`, полярное руление, тревога гарнизона, отдача и давление колец. |
| `crates/stratio-core/src/movement/{mod,rings,engine}.rs` | Гравитация масс 3 колец, щит апа Ядра (`15` с), Движки (`clamp_base_target`) и перенос патруля. |
| `crates/stratio-core/src/movement/{push,teleport}.rs` | Скольжение баз дисками (`40/50`), щиты (`+18`), Гиперпрыжок (`1.05` с) и `collect_player_vision`. |
| `crates/stratio-core/src/combat/{mod,los,targeting}.rs` | Raycast LoS, самооборона `<= 65` px, приоритет Титана, `retarget_attackers` при потере цели. |
| `crates/stratio-core/src/combat/{hitscan,melee,destroy}.rs` | `hitscan`, `melee` + отскок, разрушения, награды (вкл. Улей `5`/`120` через `pve`), `GameOver`. |
| `crates/stratio-core/src/pve/{mod,rewards}.rs` | `PveRewardPayout` и общая формула дележа прямых PvE-наград `75% / 25%` (`>= 15%`). |
| `crates/stratio-core/src/attractor/{mod,model,damage}.rs` | `Attractor` с HP/телеграфом, выбор кольца/точки, PvE-бой Турелей/дронов и выдача наград. |
| `crates/stratio-core/src/ai/{mod,director,hive}.rs` | `AiState`, `collect_ai_commands`, директор (`15` участников, `3` Улья) и логика Улья (оборона, страж, реген). |
| `crates/stratio-core/src/ai/pvp_bot/{mod,perception,economy_ai,placement,builder,missions,turrets,mobility}.rs` | PvP-боты: `BotView`, фокус `Base`/`Squad`, резерв, стройка/`Sell`, 6 миссий, режимы Турелей, кайт/ТП. |
| `crates/stratio-core/src/world/{mod,command,spawn,state}.rs` | `GameCommand`, `ParticipantKind`, `BaseShield`/`BaseMotion`, `RoomAction`, спавн Улья, цикл тика. |
| `crates/stratio-game/{Cargo.toml,src/main.rs}` | Игровая нода Axum/Tokio: `GET /health`, `GET /ws` (`4` КБ), `DEV_BYPASS_AUTH`. |
| `crates/stratio-game/src/{outbound,ws,loop_20hz}.rs` | Drop-oldest, `Join`, цикл `20` Гц (+ TPS и Фаза 1 `AiState`), лидерборд и `GameOver`. |
| `crates/stratio-game/src/visibility/{mod,fog}.rs` | Серверный туман войны, `GlobalMarkers`, Топ-3/лидерборд (без Ульев), `intruder_ping`, Аттракторы. |
| `crates/stratio-wasm/{Cargo.toml,src/lib.rs}` | WASM-контроллер `ClientApp` (`step_frame`, `attractors_flat`, `serde-wasm-bindgen`). |
| `crates/stratio-wasm/src/{views,hud_view,arena_view}.rs` | `FrameView`/DTO, `UiState`/карточка, периметр `open_hexes`, связи Узлов, перегрев дронов. |
| `crates/stratio-wasm/src/{tools,tactics,smoothing}.rs` | `InteractionMode` (+`TeleportConfirm`), `ClientState`, 60 FPS сглаживание (курс, стволы, тряска). |
| `crates/stratio-wasm/src/{net,camera}.rs` | `NetClient` (`NetSession`, `TeleportState`, `MatchData` + Аттракторы) и `Camera`. |
| `crates/stratio-wasm/src/input/{mod,gesture,double_tap,hotkeys}.rs` | `GestureTracker` (клик/пан/кисть/пинч), тач-дабл-тап (`360` мс/`38` px) и `HeldMoveKeys`. |
| `client/{package.json,tsconfig.json,index.html}` | Сборка клиента (`pixi.js` v8, `vite`, `typescript`), фон `#121316`, миникарта, DOM-HUD, `GameOver`. |
| `client/src/{main.ts,transport/ws.ts,hud/{bridge,panel}.ts}` | Старт WASM/PixiJS, WebSocket к `stratio-game`, `HudBridge` и привязка DOM (`120` мс). |
| `client/src/renderer/{stage,buildings,drones,fx,fog,minimap,palette,types}.ts` | Арена (`100` px сетка, 3 кольца + `r_eq`), 6 зданий, 3 дрона, FX (+ Аттракторы), туман, миникарта. |

## Текущий статус
- **Трек A + Фазы 1–3 + Трек C (C.1–C.3d):** полный PvP-геймплей, явные FSM, 60 FPS сглаживание, DOM-HUD + визуал прототипа, TPS, Аттракторы (`75%/25%`), 3 Улья (фикс `Shooter` + единые хелперы `spawn.rs`), директор (`15` участников) и чистые PvP-боты (`BotView`, 6 миссий, режимы Турелей, кайт/ТП). Далее — живая проверка и коммит.
