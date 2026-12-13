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
| `balance/{drones,combat}.toml` | 3 типа дронов, давление колец, 3 режима Турели, контактный бой, награды, красный туман. |
| `crates/stratio-protocol/{Cargo.toml,src/lib.rs}` | `ClientMsg`/`ServerMsg` (всё PvP, `MatchLeaderboard`, `GameOver`), `WorldSnapshot`, `postcard`. |
| `crates/stratio-core/{Cargo.toml,src/lib.rs}` | Чистое ядро (`building`, `combat`, `config`, `drone`, `economy`, `grid`, `movement`, `world`). |
| `crates/stratio-core/src/config/mod.rs` | `BalanceConfig::embedded()` — вшивает и парсит все 5 `balance/*.toml`. |
| `crates/stratio-core/src/economy/mod.rs` | `EconomyState` (Энергия до `energy_cap`, Эссенция), пассивный доход и `1.45^N`. |
| `crates/stratio-core/src/building/{mod,model,placement}.rs` | `BuildingKind`, `SlotId`, `Building` (Казарма/Турель), `BaseGrid`, правило общего ребра. |
| `crates/stratio-core/src/building/{upgrade,cascade}.rs` | `build`/`upgrade`/`sell`/`repair`, режимы Казармы/Турели, BFS-каскад и руины `3.0` с. |
| `crates/stratio-core/src/grid/{mod,axial,rhombus,welzl}.rs` | Аксиальная сетка `(q, r)`, 3 фиксированных ромба и окружность Вельцля по `open_hexes`. |
| `crates/stratio-core/src/drone/{mod,model,spawner,steering}.rs` | 3 типа дронов, спавн по `supply`, полярное руление, тревога гарнизона, отдача и давление колец. |
| `crates/stratio-core/src/movement/{mod,rings,engine}.rs` | Гравитация масс 3 колец, щит апа Ядра (`15` с), Движки (`clamp_base_target`) и перенос патруля. |
| `crates/stratio-core/src/movement/{push,teleport}.rs` | Скольжение баз дисками (`40/50`), щиты (`+18`), Гиперпрыжок (`1.05` с) и `collect_player_vision`. |
| `crates/stratio-core/src/combat/{mod,los,targeting}.rs` | Raycast LoS, самооборона `<= 65` px, приоритет Титана, `retarget_attackers` при потере цели. |
| `crates/stratio-core/src/combat/{hitscan,melee,destroy}.rs` | `hitscan` (3 режима Турели + Стрелок), `melee` + отскок, разрушения, награды, `GameOver`, красный туман. |
| `crates/stratio-core/src/world/{mod,spawn,state}.rs` | Спираль Фогеля, `PlayerBase` (`BaseShield`, `BaseMotion`), 6-фазный цикл тика `WorldState::step_tick`. |
| `crates/stratio-game/{Cargo.toml,src/main.rs}` | Игровая нода Axum/Tokio: `GET /health`, `GET /ws` (`4` КБ), `DEV_BYPASS_AUTH`. |
| `crates/stratio-game/src/{outbound,ws,loop_20hz}.rs` | Drop-oldest, таймаут `Join`, цикл `20` Гц, единый `handle_client_msg`, лидерборд и `GameOver`. |
| `crates/stratio-game/src/visibility/{mod,fog}.rs` | Серверный туман войны (Anti-MapHack), `GlobalMarkers` 1 раз/тик, Топ-3, `intruder_ping`, красный туман. |
| `crates/stratio-wasm/{Cargo.toml,src/lib.rs}` | WASM-контроллер `ClientApp` (`step_frame`, `serde-wasm-bindgen` без `.free()`). |
| `crates/stratio-wasm/src/{views,hud_view,arena_view}.rs` | `FrameView`/DTO, `UiState`/карточка, периметр `open_hexes`, связи Узлов, перегрев дронов. |
| `crates/stratio-wasm/src/{tools,tactics,smoothing}.rs` | `InteractionMode` (+`TeleportConfirm`), `ClientState`, 60 FPS сглаживание (курс, стволы, тряска). |
| `crates/stratio-wasm/src/{net,camera}.rs` | `NetClient` (`NetSession`, `TeleportState`, `MatchData`) и `Camera` (`CameraMode`, `allowVisionClamp`). |
| `crates/stratio-wasm/src/input/{mod,gesture,double_tap,hotkeys}.rs` | `GestureTracker` (клик/пан/кисть/пинч), тач-дабл-тап (`360` мс/`38` px) и `HeldMoveKeys`. |
| `client/{package.json,tsconfig.json,index.html}` | Сборка клиента (`pixi.js` v8, `vite`, `typescript`), фон `#121316`, миникарта, DOM-HUD, `GameOver`. |
| `client/src/{main.ts,transport/ws.ts,hud/{bridge,panel}.ts}` | Старт WASM/PixiJS, WebSocket к `stratio-game`, `HudBridge` и привязка DOM (`120` мс, 0 логики в TS). |
| `client/src/renderer/{stage,buildings,drones,fx,fog,minimap,palette,types}.ts` | Арена (`100` px сетка, 3 кольца + `r_eq`), 6 зданий, 3 дрона, FX, туман, миникарта, DTO. |

## Текущий статус
- **Трек A + Фазы 1–3 завершены:** полный PvP-геймплей, явные конечные автоматы, 60 FPS сглаживание под `200+` мс, DOM-HUD поверх `HudBridge`, визуал арены/баз/6 зданий/3 дронов/FX/щитов/дуг/тумана/миникарты из прототипа (0 игровой логики в TS, 0 `#[allow]` в `stratio-wasm`).
- Далее — выбор следующего трека по `docs/roadmap.md` (Трек B: `stratio-meta` + лобби/аккаунты + M3-стилизация кнопок, либо Трек C: PvE Аттракторы, Ульи и боты).
