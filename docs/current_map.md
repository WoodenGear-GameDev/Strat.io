# Живая карта текущего кода

> Обновляется на Шаге 4 каждого микрошага (см. `AGENTS.md` §3). Жёсткий лимит файла — **60 строк**.

## Точка входа
- Клиент: `client/index.html` → `client/src/main.ts` (`cd client && npm run dev` → `http://127.0.0.1:5173`).
- Проверка и сборка WASM + клиента: `node scripts/verify.mjs`.

## Сквозная цепочка исполнения
- `node scripts/verify.mjs` → `cargo check --workspace` (`stratio-core`, `stratio-wasm`) → `cargo check wasm32` → `wasm-pack build` (`client/src/wasm-pkg/`) → `tsc --noEmit` + `vite build`.
- Старт: `index.html` → `main.ts` → `await initWasm()` → `new ClientApp(w, h)` (`BalanceConfig::embedded()`, `BaseGrid`, `Camera`, `PointerTracker`, `HotkeyState`) → `mountStage(app, engine)` (`stage.ts`: 3 кольца + круг обзора `455` + Вельцль + 7 открытых гексов, `buildingsLayer`, `hoverContainer`).
- Ввод и кадр: `wheel` / `pointer*` (пан, пинч, клик-стройка `pointer_up`) / `key*` (`1–5`, `WASD`, `Space`/`Q`/`~`) / `blur` → `ClientApp`; `app.ticker` → `tick_frame(dt <= 0.1)` + `hover_hex()` (`can_place`, `rhombus: i8`) → `applyCamera` + цветное превью.

## Живые файлы в репозитории

| Файл | Зачем существует прямо сейчас |
| :--- | :--- |
| `rust-toolchain.toml` | Фиксирует канал Rust (`stable`) и таргет `wasm32-unknown-unknown`. |
| `Cargo.toml` | Корневой Rust-воркспейс (`crates/stratio-core`, `crates/stratio-wasm`). |
| `scripts/verify.mjs` | Адаптивный гейт сборки (`cargo check`, `wasm-pack`, `tsc`, `vite build`). |
| `balance/world.toml` | Параметры мира: `hex_size`, 3 кольца, `zone_base_radius`, `base_vision_extra`, `camera_wasd_speed`. |
| `crates/stratio-core/Cargo.toml` | Общее игровое ядро (`edition = "2024"`, `serde`, `toml`). |
| `crates/stratio-core/src/lib.rs` | Точка входа `stratio-core`: модули `building`, `config`, `grid` и реэкспорт `BalanceConfig`. |
| `crates/stratio-core/src/building/mod.rs` | Подключает и реэкспортирует модуль `building` (`BaseGrid`, `BuildingKind`, `SlotId`, `can_place`). |
| `crates/stratio-core/src/building/model.rs` | Модель 6 типов зданий `BuildingKind`, слоты `SlotId::Full/Rhombus` и сетка базы `BaseGrid`. |
| `crates/stratio-core/src/building/placement.rs` | Статическая таблица 6 рёбер гекса `HEX_EDGES` и правило общего ребра `can_place`. |
| `crates/stratio-core/src/config/mod.rs` | `BalanceConfig::embedded()` — вшивает и парсит `balance/world.toml`. |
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
| `client/src/main.ts` | При `?mock=1` запускает `startMockTransport()` + `mountHud()`, иначе грузит WASM и `stage.ts`. |
| `client/src/styles/hud.css` | Стили DOM-HUD 1 в 1 из прототипа (`--md-*`, `.hud-strip`, `DBG`, `.lb-panel`, `.building-card`, `.squad-bar`, `.hud-bottom`, `pointer: coarse`). |
| `client/src/hud/bridge.ts` | Контракт `HudBridge` (`HudState`, `HudAction`, `createHudBridge`) между движком и DOM-HUD. |
| `client/src/hud/index.ts` | Корневой `mountHud(root, bridge)` со слоем `.hud` и блокировкой протекания pointer/wheel-событий. |
| `client/src/hud/stats.ts` | Верхняя полоса статов, кнопка `Ядро <lvl>`, панель `DBG`, троттлинг 150 мс (`prev !== next`). |
| `client/src/hud/toolbar.ts` | Нижняя панель инструментов (5 строек, 3 действия, гиперпрыжок) с переключением `activeTool`. |
| `client/src/hud/tactical_bar.ts` | Полоса 4 тактических кнопок (`База`, `Дроны`, `Автоподкреп`, `Домой`) над тулбаром. |
| `client/src/hud/selection.ts` | Карточка выделенного здания (HP, ремонт, режимы Турели/Казармы, апгрейд, продажа). |
| `client/src/hud/leaderboard.ts` | Правый верхний лидерборд матча (топ-5 записей, `.is-self`, сворачивание). |
| `client/src/transport/mock.ts` | Автономный `?mock=1` транспорт: тестовые данные в `HudBridge` и реакция на действия HUD. |
| `client/src/renderer/stage.ts` | Сцена PixiJS (`world`, кольца, открытая сетка, `buildingsLayer`, цветное превью) и события к `ClientApp`. |

## Текущий статус
- **Микрошаг A.3.3b завершён:** `BaseGrid` подключён в `ClientApp`, работают клавиши `1–5`, клик-стройка в `pointer_up`, `Vec<BuildingView>` и цветное превью `can_place` в `stage.ts`.
- **Этап B.1 (B.1.1–B.1.6) завершён:** готовы `HudBridge`, `?mock=1`, `stats`, `toolbar`, `tactical_bar`, `selection`, `leaderboard` и `hud.css`.
- Следующие микрошаги — **A.3.4** (`balance/buildings.toml`, экономика/апгрейды) и **B.2.1** (`crates/stratio-meta/` — SQLite WAL, `accounts`/`sessions`, `/health`).
