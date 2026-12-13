# Живая карта текущего кода

> Обновляется на Шаге 4 каждого микрошага (см. `AGENTS.md` §3). Жёсткий лимит файла — **60 строк**.

## Точка входа
- Клиент: `client/index.html` → `client/src/main.ts` (`cd client && npm run dev` → `http://127.0.0.1:5173`).
- Проверка и сборка WASM + клиента: `node scripts/verify.mjs`.

## Сквозная цепочка исполнения
- `node scripts/verify.mjs` → `cargo check --workspace` (`stratio-core`, `stratio-wasm`) → `cargo check wasm32` → `wasm-pack build` (`client/src/wasm-pkg/`) → `tsc --noEmit` + `vite build`.
- Старт: `index.html` → `main.ts` → `await initWasm()` → `new ClientApp(w, h)` (1 раз грузит `BalanceConfig::embedded()`, `Camera`, `PointerTracker`) → `mountStage(app, engine)` (`stage.ts`: 3 кольца + круг обзора `455`, Ядро, `hoverHex`).
- Ввод: `wheel` / `pointerdown|move|up|cancel` / `Space` → `ClientApp` (`zoom_at`, `PointerTracker` 1-пальцевый пан с порогом `6/12` px и 2-пальцевый `pinch-zoom + пан`, `reset_to_base`, `hover_hex_at`) → `applyCamera` + `hoverHex`.

## Живые файлы в репозитории

| Файл | Зачем существует прямо сейчас |
| :--- | :--- |
| `rust-toolchain.toml` | Фиксирует канал Rust (`stable`) и таргет `wasm32-unknown-unknown`. |
| `Cargo.toml` | Корневой Rust-воркспейс (`crates/stratio-core`, `crates/stratio-wasm`). |
| `scripts/verify.mjs` | Адаптивный гейт сборки (`cargo check`, `wasm-pack`, `tsc`, `vite build`). |
| `balance/world.toml` | Параметры мира: `hex_size`, 3 кольца, `zone_base_radius`, `base_vision_extra`. |
| `crates/stratio-core/Cargo.toml` | Общее игровое ядро (`edition = "2024"`, `serde`, `toml`). |
| `crates/stratio-core/src/lib.rs` | Точка входа `stratio-core`: модули `config`, `grid` и реэкспорт `BalanceConfig`. |
| `crates/stratio-core/src/config/mod.rs` | `BalanceConfig::embedded()` — вшивает и парсит `balance/world.toml`. |
| `crates/stratio-core/src/grid/mod.rs` | Подключает и реэкспортирует `axial` (`AxialCoord`, `pixel_to_axial`, `axial_to_pixel`). |
| `crates/stratio-core/src/grid/axial.rs` | Аксиальная сетка pointy-top `(q, r)` и кубическое округление `cube_round`. |
| `crates/stratio-wasm/Cargo.toml` | WASM-крейт (`edition = "2024"`, `cdylib`, `stratio-core`, `wasm-bindgen`). |
| `crates/stratio-wasm/src/lib.rs` | Главный `ClientApp` (`BalanceConfig` + `Camera` + `PointerTracker`), экспорт в TS через `wasm-bindgen`. |
| `crates/stratio-wasm/src/camera.rs` | Камера `База`: зум к курсору (`0.55..1.85`), пан, `clamp_to_vision`, `screen_to_world`. |
| `crates/stratio-wasm/src/input/mod.rs` | Подключает и реэкспортирует модуль ввода (`PointerTracker`). |
| `crates/stratio-wasm/src/input/pointer.rs` | Единый `PointerEvent` (пороги `6/12` px, 1-пальцевый пан, 2-пальцевый `pinch-zoom + пан`). |
| `client/package.json` | Зависимости клиента (`pixi.js` v8, `vite`, `typescript`) и скрипты `dev`/`build`/`preview`. |
| `client/tsconfig.json` | Строгие настройки TypeScript для `client/src/`. |
| `client/index.html` | Полноэкранная страница клиента (`touch-action: none` на `canvas`), грузит `/src/main.ts`. |
| `client/src/main.ts` | Загружает WASM, создаёт `new ClientApp(w, h)` и передаёт в `mountStage`. |
| `client/src/renderer/stage.ts` | Сцена PixiJS (`world`, кольца, круг обзора, Ядро, `hoverHex`) и привязка событий к `ClientApp`. |

## Текущий статус
- **Микрошаг A.2.5 завершён:** единый `PointerEvent` перенесён в Rust (`PointerTracker` с порогами `6/12` px и 2-пальцевым `pinch-zoom + пан`), TS больше не хранит состояние жестов.
- Следующий микрошаг — **A.2.6** (`camera_wasd_speed` в `world.toml`, `WASD`/хоткеи и цикл `tick_frame(dt)` с пересчётом `hover` — завершение Этапа A.2).
