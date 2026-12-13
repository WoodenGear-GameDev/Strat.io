# Живая карта текущего кода

> Обновляется на Шаге 4 каждого шага (`AGENTS.md` §3). Жёсткий лимит файла — **60 строк**.

## Точка входа
- Сервер: `DEV_BYPASS_AUTH=1 cargo run -p stratio-game` → `http://127.0.0.1:8081` (`GET /health`, `GET /ws`).
- Клиент: `cd client && npm run dev` → `http://127.0.0.1:5173` (подключается к `stratio-game` сразу; опционально `?name=P1&ws=...`).
- Гейт сборки: `node scripts/verify.mjs` (`cargo check --workspace`, `wasm32`, `wasm-pack`, `tsc` + `vite build`).

## Сквозная цепочка исполнения
- Старт: `index.html` → `main.ts` (`ClientApp`, `mountStage`, `connectGameSocket`, `mountMinimap`, тактический HUD `120` мс).
- Тик/кадр: ввод (`pointer*`/`double_tap`/`key*`/`TeleportAim`/ПКМ) → `ClientApp` (предикт стройки + `pendingTp`) → `ws.ts` ↔ `stratio-game` (`ws.rs` → `loop_20hz.rs` `20` Гц → `visibility/fog.rs` → `outbound.rs`) → `Snapshot`/`MatchLeaderboard`/`GameOver` → `stage.ts` + `drones.ts` + `fx.ts` + `fog.ts` + `minimap.ts`.

## Живые файлы в репозитории

| Файл | Зачем существует прямо сейчас |
| :--- | :--- |
| `rust-toolchain.toml`, `Cargo.toml`, `scripts/verify.mjs` | Тулчейн `stable` + `wasm32`, 4 крейта воркспейса, адаптивный гейт сборки. |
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
| `crates/stratio-core/src/movement/{mod,rings,engine}.rs` | Гравитация масс 3 колец, `hq_upgrade_shield`, Движки, авто-подлёт и перенос патруля. |
| `crates/stratio-core/src/movement/{push,teleport}.rs` | Скольжение баз дисками (`40/50`), щиты (`+18`), Гиперпрыжок (`1.05` с) и `collect_player_vision`. |
| `crates/stratio-core/src/combat/{mod,los,targeting}.rs` | Raycast LoS, `Shared Breach Target`, самооборона `<= 65` px, приоритет Титана, перевод фокуса к Ядру. |
| `crates/stratio-core/src/combat/{hitscan,melee,destroy}.rs` | `hitscan`, `melee` + отскок, разрушения, награды (вкл. Улей `5`/`120` через `pve`), `GameOver`. |
| `crates/stratio-core/src/pve/{mod,rewards}.rs` | `PveRewardPayout` и общая формула дележа прямых PvE-наград `75% / 25%` (`>= 15%`). |
| `crates/stratio-core/src/ai/{mod,director,hive}.rs` | `AiState`, `collect_ai_commands`, директор (`15` участников, `3` Улья) и логика Улья (оборона, страж, реген). |
| `crates/stratio-core/src/ai/pvp_bot/{mod,build,tactics,mobility}.rs` | PvP-боты: 7 архетипов, фокус `Base`/`Squad`, стройка/`Sell`, 6 миссий, туман, Турели, Движки/ТП. |
| `crates/stratio-core/src/attractor/{mod,model,damage}.rs` | `Attractor` с HP/телеграфом, выбор кольца/точки, PvE-бой Турелей/дронов и выдача наград. |
| `crates/stratio-core/src/world/{mod,command,spawn,state}.rs` | `GameCommand`, `ParticipantKind`, `PlayerBase`, `RoomAction`, спавн/застройка Улья, цикл тика. |
| `crates/stratio-game/{Cargo.toml,src/main.rs}` | Игровая нода Axum/Tokio: `GET /health`, `GET /ws` (`4` КБ), `DEV_BYPASS_AUTH`. |
| `crates/stratio-game/src/{outbound,ws,loop_20hz}.rs` | Drop-oldest, таймаут `Join`, цикл `20` Гц (+ Фаза 1 `AiState`), `MatchLeaderboard` (`1` Гц) и `GameOver`. |
| `crates/stratio-game/src/visibility/{mod,fog}.rs` | Серверный туман войны, деградация `Entity`, Топ-3/лидерборд (без Ульев), `intruder_ping`, Аттракторы. |
| `crates/stratio-wasm/{Cargo.toml,src/lib.rs}` | Тонкий фасад `ClientApp` (без оффлайн-песочницы; связывает `views`, `tools`, `squad`, `camera`, `net`). |
| `crates/stratio-wasm/src/{views,tools,squad}.rs` | DTO/буферы PixiJS, `ActiveTool` (`TeleportAim`), отряд, выбор врага, режимы Казармы/Турели. |
| `crates/stratio-wasm/src/{net,camera}.rs` | `NetClient` (`pending_cmds`, `pendingTp`, боевые события) и `Camera` (`follow_transfer`, `allowVisionClamp`). |
| `crates/stratio-wasm/src/input/{mod,brush,double_tap,pointer,hotkeys}.rs` | `PointerEvent`, свайп-кисть, тач-дабл-тап и хоткеи (`1–5`, `U/R/X/T`, `Q/E/Tab/Space/F/H`). |
| `client/{package.json,tsconfig.json,index.html}` | Сборка клиента (`pixi.js` v8, `vite`, `typescript`), канвас, миникарта, HUD и `GameOver`. |
| `client/src/main.ts`, `client/src/transport/ws.ts` | Инициализация WASM/PixiJS, безусловный WebSocket к `stratio-game`, панель HUD `120` мс. |
| `client/src/renderer/{stage,drones,fx,fog,minimap}.ts` | `stage.ts` (базы + HP), `drones.ts`, `fx.ts` (трассеры/щиты/ТП/Аттракторы), `fog.ts`, `minimap.ts` (+ Аттракторы). |

## Текущий статус
- **Трек A (Этапы A.1–A.6) завершён:** полный PvP-геймплей (3 режима Турели + `hitscan`, контактный отскок `melee`, щиты `40/15` с, Движки, гравитация колец, Гиперпрыжок + `pendingTp` + `follow_transfer`, смерть Ядра + `GameOver`, серверный + визуальный туман войны, миникарта, лидерборд матча). Оффлайн-песочница удалена.
- **Трек C (Этапы C.1–C.3 завершены):** конфиги `pve.toml`/`ai.toml`, Аттракторы с HP (`75%/25%`), 3 аванпоста Улья (самооборона, страж Кольца 1, регенерация, награды `5`/`120`), директор (`15` участников) и PvP-боты (`7` архетипов, честный туман войны, `GameCommand`).
