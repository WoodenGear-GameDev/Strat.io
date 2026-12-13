# Живая карта текущего кода

> Обновляется на Шаге 4 каждого микрошага (см. `AGENTS.md` §3). Жёсткий лимит файла — **60 строк**.

## Точка входа
- Клиент: `client/index.html` → `client/src/main.ts` (`cd client && npm run dev` → `http://127.0.0.1:5173`).
- Проверка и сборка WASM + клиента: `node scripts/verify.mjs`.

## Сквозная цепочка исполнения
- `node scripts/verify.mjs` → `cargo check --workspace` (`stratio-core`, `stratio-wasm`) → `cargo check wasm32` → `wasm-pack build` (`client/src/wasm-pkg/`) → `tsc --noEmit` + `vite build`.
- Старт: `index.html` → `main.ts` → `await initWasm()` → `new ClientApp(w, h)` (`BalanceConfig::embedded()`, `BaseGrid`, `EconomyState`, `Camera`, `PointerTracker`, `HotkeyState`) → `mountStage(app, engine)` (`stage.ts`: 3 кольца + круг обзора `455` + Вельцль + 7 открытых гексов, `buildingsLayer`, `hoverContainer`).
- Ввод и кадр: `wheel` / `pointer*` (пан, пинч, клик-стройка `building::build`) / `key*` (`1–5`, `WASD`, `Space`/`Q`/`~`) / `blur` → `ClientApp`; `app.ticker` → `tick_frame(dt <= 0.1)` (`step_income`, `step_repairs`, `WASD`) + `hover_hex()` (`can_place` + `can_afford`) → `applyCamera` + цветное превью.

## Живые файлы в репозитории

| Файл | Зачем существует прямо сейчас |
| :--- | :--- |
| `rust-toolchain.toml` | Фиксирует канал Rust (`stable`) и таргет `wasm32-unknown-unknown`. |
| `Cargo.toml` | Корневой Rust-воркспейс (`crates/stratio-core`, `crates/stratio-wasm`). |
| `scripts/verify.mjs` | Адаптивный гейт сборки (`cargo check`, `wasm-pack`, `tsc`, `vite build`). |
| `balance/world.toml` | Параметры мира: `hex_size`, 3 кольца, `zone_base_radius`, `base_vision_extra`, `camera_wasd_speed`. |
| `balance/buildings.toml` | Характеристики 6 видов модулей × 3 уровня (`cost`, `essence_cost`, `hp`, `energy_cap`, `income_per_sec`, `1.45`). |
| `balance/economy.toml` | Параметры экономики: `starting_energy`, возвраты продажи (`75%/50%`) и параметры ремонта. |
| `crates/stratio-core/Cargo.toml` | Общее игровое ядро (`edition = "2024"`, `serde`, `toml`). |
| `crates/stratio-core/src/lib.rs` | Точка входа `stratio-core`: модули `building`, `config`, `economy`, `grid` и реэкспорт `BalanceConfig`. |
| `crates/stratio-core/src/building/mod.rs` | Подключает и реэкспортирует `model`, `placement` и `upgrade`. |
| `crates/stratio-core/src/building/model.rs` | `BuildingKind`, `SlotId`, `Building` (уровень, HP, вложения, ремонт) и `BaseGrid` (`rebuild_open_hexes`). |
| `crates/stratio-core/src/building/placement.rs` | Статическая таблица `HEX_EDGES`, запрет Узла до Ядра Lv3 и правило общего ребра `can_place`. |
| `crates/stratio-core/src/building/upgrade.rs` | Операции базы: `build`, `can_upgrade`, `upgrade` (`min(hq_lvl+1, 3)`), `sell` (`75%/50%`), `start_repair`, `step_repairs`. |
| `crates/stratio-core/src/config/mod.rs` | `BalanceConfig::embedded()` — вшивает и парсит `world.toml`, `buildings.toml` и `economy.toml`. |
| `crates/stratio-core/src/economy/mod.rs` | `EconomyState` (Энергия до `energy_cap`, Эссенция), пассивный доход и цены (`1.45^N`). |
| `crates/stratio-core/src/grid/mod.rs` | Подключает и реэкспортирует `axial`, `rhombus` и `welzl`. |
| `crates/stratio-core/src/grid/axial.rs` | Аксиальная сетка `(q, r)`, `cube_round`, `core_hex_radius`, `insert_hex_disk` (`hex_distance`). |
| `crates/stratio-core/src/grid/rhombus.rs` | 3 фиксированных ромба `Rhombus(0..=2)`, `unit_hex_vertex`, `unit_rhombus_vertices`, `nearest_rhombus`. |
| `crates/stratio-core/src/grid/welzl.rs` | Минимальная окружность Вельцля по центрам `open_hexes` + `hex_size`. |
| `crates/stratio-wasm/Cargo.toml` | WASM-крейт (`edition = "2024"`, `cdylib`, `stratio-core`, `wasm-bindgen`). |
| `crates/stratio-wasm/src/lib.rs` | Главный `ClientApp` (`BalanceConfig`, `BaseGrid`, `Camera`, ввод, `buildings()`, `hover_hex()`), экспорт в TS. |
| `crates/stratio-wasm/src/camera.rs` | Камера `База`: зум к курсору (`0.55..1.85`), пан, `clamp_to_vision`, `screen_to_world`. |
| `crates/stratio-wasm/src/input/mod.rs` | Подключает и реэкспортирует модуль ввода (`PointerTracker`, `HotkeyState`). |
| `crates/stratio-wasm/src/input/pointer.rs` | Единый `PointerEvent` (пороги `6/12` px, 1-пальцевый пан, 2-пальцевый пинч, клик в `on_up`). |
| `crates/stratio-wasm/src/input/hotkeys.rs` | Клавиатура ПК (`WASD`/Стрелки с нормализацией диагонали, `Space`/`Q`/`~`, сброс по `blur`). |
| `client/package.json` | Зависимости клиента (`pixi.js` v8, `vite`, `typescript`) и скрипты `dev`/`build`/`preview`. |
| `client/tsconfig.json` | Строгие настройки TypeScript для `client/src/`. |
| `client/index.html` | Полноэкранная страница клиента (`touch-action: none` на `canvas`), грузит `/src/main.ts`. |
| `client/src/main.ts` | Загружает WASM, создаёт `new ClientApp(w, h)` и передаёт в `mountStage`. |
| `client/src/renderer/stage.ts` | Сцена PixiJS (`world`, кольца, открытая сетка, `buildingsLayer`, цветное превью) и события к `ClientApp`. |

## Текущий статус
- **Микрошаг A.3.4 завершён:** добавлены `balance/buildings.toml`, `balance/economy.toml`, `Building` с уровнями/HP/ремонтом, `EconomyState` (доход до `energy_cap` без оверкапа, `1.45^N`), `build`/`upgrade`/`sell`/`repair` и стыковка с `ClientApp`.
- Следующий микрошаг — **A.3.5** (BFS-каскад обрушения `grid/cascade.rs` и руины `3.0` с).
