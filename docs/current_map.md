# Живая карта текущего кода

> Обновляется на Шаге 4 каждого микрошага (см. `AGENTS.md` §3). Жёсткий лимит файла — **60 строк**.

## Точка входа
- Клиент: `client/index.html` → `client/src/main.ts` (`cd client && npm run dev` → `http://127.0.0.1:5173`).
- Проверка и сборка WASM + клиента: `node scripts/verify.mjs`.

## Сквозная цепочка исполнения
- `node scripts/verify.mjs` → `cargo check --workspace` (`stratio-core`, `stratio-wasm`) → `cargo check wasm32` → `wasm-pack build` (`client/src/wasm-pkg/`) → `tsc --noEmit` + `vite build`.
- Старт: `index.html` → `main.ts` → `await initWasm()` → `new ClientApp(w, h)` (`BalanceConfig::embedded()`, `BaseGrid`, `EconomyState`, `Camera`, `PointerTracker`, `BrushState`, `HotkeyState`) → `mountStage(app, engine)` (`stage.ts`: 3 кольца + круг обзора `455`, динамические `openGrid`, `welzlRing`, `buildingsLayer`, `hoverContainer`).
- Ввод и кадр: `wheel` / `pointer*` (пан, пинч, единый клик/свайп `BrushState` + буфер `+1.5` гекса, ПКМ) / `key*` (`1–5`, `U`/`R`/`X`/`Esc`, `WASD`, `Space`/`Q`/`~`) / `blur` → `ClientApp`; `app.ticker` → `tick_frame(dt <= 0.1)` (`step_income`, `step_repairs`, `step_ruins`, `WASD`) + `hover_hex()` → `applyCamera` + цветное превью.

## Живые файлы в репозитории

| Файл | Зачем существует прямо сейчас |
| :--- | :--- |
| `rust-toolchain.toml` | Фиксирует канал Rust (`stable`) и таргет `wasm32-unknown-unknown`. |
| `Cargo.toml` | Корневой Rust-воркспейс (`crates/stratio-core`, `crates/stratio-wasm`). |
| `scripts/verify.mjs` | Адаптивный гейт сборки (`cargo check`, `wasm-pack`, `tsc`, `vite build`). |
| `balance/world.toml` | Параметры мира: `hex_size`, 3 кольца, `zone_base_radius`, `base_vision_extra`, `camera_wasd_speed`. |
| `balance/buildings.toml` | Характеристики 6 видов модулей × 3 уровня (`cost`, `essence_cost`, `hp`, `energy_cap`, `income_per_sec`, `1.45`, `ruin_sec`). |
| `balance/economy.toml` | Параметры экономики: `starting_energy`, возвраты продажи (`75%/50%`) и параметры ремонта. |
| `crates/stratio-core/Cargo.toml` | Общее игровое ядро (`edition = "2024"`, `serde`, `toml`). |
| `crates/stratio-core/src/lib.rs` | Точка входа `stratio-core`: модули `building`, `config`, `economy`, `grid` и реэкспорт `BalanceConfig`. |
| `crates/stratio-core/src/building/mod.rs` | Подключает и реэкспортирует `cascade`, `model`, `placement` и `upgrade`. |
| `crates/stratio-core/src/building/cascade.rs` | BFS-каскад от Ядра (`collapse_disconnected`), вражеское разрушение (`destroy_building`) и таймер руин (`step_ruins`). |
| `crates/stratio-core/src/building/model.rs` | `BuildingKind`, `SlotId`, `Building` (уровень, HP, вложения, ремонт) и `BaseGrid` (`ruins`, `rebuild_open_hexes`). |
| `crates/stratio-core/src/building/placement.rs` | Таблица `HEX_EDGES`, `adjacent_live_slots`, запрет Узла до Ядра Lv3, блокировка руинами и `can_place`. |
| `crates/stratio-core/src/building/upgrade.rs` | Операции базы: `build`, `can_upgrade`, `upgrade`, `sell` (с каскадом без руин), `start_repair`, `step_repairs`. |
| `crates/stratio-core/src/config/mod.rs` | `BalanceConfig::embedded()` — вшивает и парсит `world.toml`, `buildings.toml` и `economy.toml`. |
| `crates/stratio-core/src/economy/mod.rs` | `EconomyState` (Энергия до `energy_cap`, Эссенция), пассивный доход и цены (`1.45^N`). |
| `crates/stratio-core/src/grid/mod.rs` | Подключает и реэкспортирует `axial`, `rhombus` и `welzl`. |
| `crates/stratio-core/src/grid/axial.rs` | Аксиальная сетка `(q, r)`, `cube_round`, `core_hex_radius`, `insert_hex_disk` (`hex_distance`). |
| `crates/stratio-core/src/grid/rhombus.rs` | 3 фиксированных ромба `Rhombus(0..=2)`, `unit_hex_vertex`, `unit_rhombus_vertices`, `nearest_rhombus`. |
| `crates/stratio-core/src/grid/welzl.rs` | Минимальная окружность Вельцля по центрам `open_hexes` + `hex_size`. |
| `crates/stratio-wasm/Cargo.toml` | WASM-крейт (`edition = "2024"`, `cdylib`, `stratio-core`, `wasm-bindgen`). |
| `crates/stratio-wasm/src/lib.rs` | Главный `ClientApp` (`ActiveTool`, свайп-инструменты, буфер `+1.5` гекса, камера, `buildings()`, `hover_hex()`). |
| `crates/stratio-wasm/src/camera.rs` | Камера `База`: зум к курсору (`0.55..1.85`), пан, `clamp_to_vision`, `screen_to_world`. |
| `crates/stratio-wasm/src/input/mod.rs` | Подключает и реэкспортирует модуль ввода (`BrushState`, `PointerTracker`, `HotkeyState`). |
| `crates/stratio-wasm/src/input/brush.rs` | Свайп-кисть `BrushState`: интерполяция `< R_hex / 2` (`sample_segment`) и защита `processed_in_stroke`. |
| `crates/stratio-wasm/src/input/pointer.rs` | Единый `PointerEvent` (пороги `6/12` px, 1-пальцевый пан, 2-пальцевый пинч, клик в `on_up`). |
| `crates/stratio-wasm/src/input/hotkeys.rs` | Клавиатура ПК (`WASD`/Стрелки с нормализацией диагонали, `Space`/`Q`/`~`, сброс по `blur`). |
| `client/package.json` | Зависимости клиента (`pixi.js` v8, `vite`, `typescript`) и скрипты `dev`/`build`/`preview`. |
| `client/tsconfig.json` | Строгие настройки TypeScript для `client/src/`. |
| `client/index.html` | Полноэкранная страница клиента (`touch-action: none` на `canvas`), грузит `/src/main.ts`. |
| `client/src/main.ts` | При `?mock=1` запускает `startMockTransport()` + `mountHud()`, иначе грузит WASM и `stage.ts`. |
| `client/src/styles/hud.css` | Стили DOM-HUD 1 в 1 из прототипа (`--md-*`, `.hud-strip`, `DBG`, `.lb-panel`, `.building-card`, `.squad-bar`, `.hud-bottom`, `pointer: coarse`). |
| `client/src/hud/bridge.ts`, `index.ts` | Контракт `HudBridge` (`HudState`, `HudAction`) и корневой `mountHud(root, bridge)` с блокировкой протекания событий. |
| `client/src/hud/{stats,toolbar,tactical_bar,selection,leaderboard}.ts` | Виджеты HUD: статы + `Ядро` + `DBG`, тулбар, 4 тактические кнопки, карточка здания, топ-5 матча. |
| `client/src/transport/mock.ts` | Автономный `?mock=1` транспорт: тестовые данные в `HudBridge` и реакция на действия HUD. |
| `client/src/renderer/stage.ts` | Сцена PixiJS (`world`, кольца, `redrawBase` для сетки/Вельцля/зданий, превью) и события к `ClientApp`. |

## Текущий статус
- **Микрошаг A.3.6 завершён:** добавлены режимы `ActiveTool` (`1–5`/`U`/`R`/`X`/`Esc`), свайп-кисть `input/brush.rs` (`< R_hex / 2`, `processed_in_stroke`), буфер `+1.5` гекса, ПКМ-отмена/пан и `redrawBase` (`openGrid` + `welzlRing` + `buildingsLayer`).
- **Этап B.1 (B.1.1–B.1.6) завершён:** готовы `HudBridge`, `?mock=1`, `stats`, `toolbar`, `tactical_bar`, `selection`, `leaderboard` и `hud.css`.
- Следующие шаги — завершение **A.3** / **A.4** (`stratio-protocol` + `stratio-game`) и **B.2.1** (`crates/stratio-meta/` — SQLite WAL, `accounts`/`sessions`, `/health`).
