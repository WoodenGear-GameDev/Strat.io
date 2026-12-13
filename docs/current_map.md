# Живая карта текущего кода

> Обновляется на Шаге 4 каждого микрошага (см. `AGENTS.md` §3). Жёсткий лимит файла — **60 строк**.

## Точка входа
- Клиент: `client/index.html` → `client/src/main.ts` (`cd client && npm run dev` → `http://127.0.0.1:5173`).
- Проверка и сборка WASM + клиента: `node scripts/verify.mjs`.

## Сквозная цепочка исполнения
- `node scripts/verify.mjs` → `cargo check --workspace` (`stratio-core`, `stratio-wasm`) → `cargo check wasm32` → `wasm-pack build` (`client/src/wasm-pkg/`) → `tsc --noEmit` + `vite build`.
- Старт: `index.html` → `main.ts` → `await initWasm()` → `new ClientApp(w, h)` (1 раз грузит `BalanceConfig::embedded()`, `Camera`, `PointerTracker`, `HotkeyState`) → `mountStage(app, engine)` (`stage.ts`: 3 кольца + круг обзора `455` + круг Вельцля + 7 открытых гексов, Ядро, `hoverHex`).
- Ввод и кадр: `wheel` / `pointer*` / `key*` / `blur` → `ClientApp` (`PointerTracker`, `HotkeyState`); `app.ticker` (60–144 FPS) → `tick_frame(dt <= 0.1)` (`WASD`/Стрелки) + `hover_hex()` (`pixel_to_axial`, `nearest_rhombus`) → `applyCamera` + `hoverHex` (с 3 дочерними ромбами).

## Живые файлы в репозитории

| Файл | Зачем существует прямо сейчас |
| :--- | :--- |
| `rust-toolchain.toml` | Фиксирует канал Rust (`stable`) и таргет `wasm32-unknown-unknown`. |
| `Cargo.toml` | Корневой Rust-воркспейс (`crates/stratio-core`, `crates/stratio-wasm`). |
| `scripts/verify.mjs` | Адаптивный гейт сборки (`cargo check`, `wasm-pack`, `tsc`, `vite build`). |
| `balance/world.toml` | Параметры мира: `hex_size`, 3 кольца, `zone_base_radius`, `base_vision_extra`, `camera_wasd_speed`. |
| `crates/stratio-core/Cargo.toml` | Общее игровое ядро (`edition = "2024"`, `serde`, `toml`). |
| `crates/stratio-core/src/lib.rs` | Точка входа `stratio-core`: модули `config`, `grid` и реэкспорт `BalanceConfig`. |
| `crates/stratio-core/src/config/mod.rs` | `BalanceConfig::embedded()` — вшивает и парсит `balance/world.toml`. |
| `crates/stratio-core/src/grid/mod.rs` | Подключает и реэкспортирует `axial`, `rhombus` и `welzl`. |
| `crates/stratio-core/src/grid/axial.rs` | Аксиальная сетка `(q, r)`, `cube_round`, `core_hex_radius`, `insert_hex_disk` (`hex_distance`). |
| `crates/stratio-core/src/grid/rhombus.rs` | 3 фиксированных ромба `Rhombus(0..=2)`, `unit_hex_vertex`, `unit_rhombus_vertices`, `nearest_rhombus`. |
| `crates/stratio-core/src/grid/welzl.rs` | Минимальная окружность Вельцля по центрам `open_hexes` + `hex_size`. |
| `crates/stratio-wasm/Cargo.toml` | WASM-крейт (`edition = "2024"`, `cdylib`, `stratio-core`, `wasm-bindgen`). |
| `crates/stratio-wasm/src/lib.rs` | Главный `ClientApp` (`BalanceConfig`, `Camera`, `PointerTracker`, `HotkeyState`, `tick_frame`), экспорт в TS. |
| `crates/stratio-wasm/src/camera.rs` | Камера `База`: зум к курсору (`0.55..1.85`), пан, `clamp_to_vision`, `screen_to_world`. |
| `crates/stratio-wasm/src/input/mod.rs` | Подключает и реэкспортирует модуль ввода (`PointerTracker`, `HotkeyState`). |
| `crates/stratio-wasm/src/input/pointer.rs` | Единый `PointerEvent` (пороги `6/12` px, 1-пальцевый пан, 2-пальцевый `pinch-zoom + пан`). |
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
| `client/src/renderer/stage.ts` | Сцена PixiJS (`world`, кольца, круг обзора, Ядро, `hoverHex`) и привязка событий к `ClientApp`. |

## Текущий статус
- **Микрошаг A.3.2 завершён:** добавлены `open_hexes` диска Ядра (`insert_hex_disk`), минимальная окружность Вельцля по центрам `open_hexes` + `hex_size` (`grid/welzl.rs`) и отрисовка открытой строительной сетки + зелёного круга Вельцля.
- **Микрошаг B.1.1 завершён:** оформлен контракт `HudBridge` (`client/src/hud/bridge.ts`) и автономный режим `?mock=1` (`client/src/transport/mock.ts` + ветка в `client/src/main.ts`).
- **Микрошаг B.1.2 завершён:** добавлены `client/src/styles/hud.css`, `client/src/hud/stats.ts` и `client/src/hud/index.ts`, подключены в `?mock=1` (`client/src/main.ts`).
- **Микрошаг B.1.3 завершён:** добавлена нижняя панель инструментов `client/src/hud/toolbar.ts` (5 строек, 3 действия, гиперпрыжок) и стили `.hud-bottom`/`.toolbar` в `client/src/styles/hud.css`.
- **Микрошаг B.1.4 завершён:** добавлена полоса 4 тактических кнопок `client/src/hud/tactical_bar.ts` и стили `.squad-bar`/`.squad-pill` в `client/src/styles/hud.css`.
- **Микрошаг B.1.5 завершён:** добавлена карточка выделенного здания `client/src/hud/selection.ts` (HP, ремонт, режимы Турели/Казармы, улучшение/продажа) и стили `.building-card` в `client/src/styles/hud.css`.
- **Микрошаг B.1.6 завершён:** добавлен лидерборд матча `client/src/hud/leaderboard.ts` (`.hud-top-right`, `.lb-panel`, топ-5, `.is-self`) и стили в `client/src/styles/hud.css`.
- Следующие шаги — **A.3.3** (`balance/buildings.toml`, модель модулей, правило общего ребра `placement.rs`) и **B.1.7** (экран `GameOver`).
