# Живая карта текущего кода

> Обновляется на Шаге 4 каждого микрошага (см. `AGENTS.md` §3). Жёсткий лимит файла — **60 строк**.

## Точка входа
- Клиент: `client/index.html` → `client/src/main.ts` (`cd client && npm run dev` → `http://127.0.0.1:5173`).
- Проверка и сборка WASM + клиента: `node scripts/verify.mjs`.

## Сквозная цепочка исполнения
- `node scripts/verify.mjs` → `cargo check --workspace` (`stratio-core`, `stratio-wasm`) → `cargo check wasm32` → `wasm-pack build` (`client/src/wasm-pkg/`) → `tsc --noEmit` + `vite build`.
- Старт: `client/index.html` → `main.ts` (`bootstrap()`) → `await initWasm()` → `arena_config()` + `unit_hex_vertices()` → `mountStage()` (`stage.ts`: контейнер `world` с 3 кольцами, Ядром и `hoverHex` в масштабе `1.0`).
- Hover: `pointermove` → `world.toLocal` → `snap_to_hex()` (`stratio-wasm` → `pixel_to_axial` + `axial_to_pixel` в `stratio-core`) → `hoverHex.position.set(...)` → `snap.free()`.

## Живые файлы в репозитории

| Файл | Зачем существует прямо сейчас |
| :--- | :--- |
| `rust-toolchain.toml` | Фиксирует канал Rust (`stable`) и таргет `wasm32-unknown-unknown`. |
| `Cargo.toml` | Корневой Rust-воркспейс (`crates/stratio-core`, `crates/stratio-wasm`). |
| `scripts/verify.mjs` | Адаптивный гейт сборки (`cargo check`, `wasm-pack`, `tsc`, `vite build`). |
| `balance/world.toml` | Параметры мира: `hex_size`, `ring1_radius`, `ring2_radius`, `map_radius`. |
| `crates/stratio-core/Cargo.toml` | Общее игровое ядро (`edition = "2024"`, `serde`, `toml`). |
| `crates/stratio-core/src/lib.rs` | Точка входа `stratio-core`: модули `config`, `grid` и реэкспорт `BalanceConfig`. |
| `crates/stratio-core/src/config/mod.rs` | `BalanceConfig::embedded()` — вшивает и парсит `balance/world.toml`. |
| `crates/stratio-core/src/grid/mod.rs` | Подключает и реэкспортирует `axial` (`AxialCoord`, `pixel_to_axial`, `axial_to_pixel`). |
| `crates/stratio-core/src/grid/axial.rs` | Аксиальная сетка pointy-top `(q, r)` и кубическое округление `cube_round`. |
| `crates/stratio-wasm/Cargo.toml` | WASM-крейт (`edition = "2024"`, `cdylib`, `stratio-core`, `wasm-bindgen`). |
| `crates/stratio-wasm/src/lib.rs` | Экспортирует `arena_config()`, `unit_hex_vertices()` и `snap_to_hex()` в TS. |
| `client/package.json` | Зависимости клиента (`pixi.js` v8, `vite`, `typescript`) и скрипты `dev`/`build`/`preview`. |
| `client/tsconfig.json` | Строгие настройки TypeScript для `client/src/`. |
| `client/index.html` | Полноэкранная страница клиента (`touch-action: none` на `canvas`), грузит `/src/main.ts`. |
| `client/src/main.ts` | Загружает `stratio-wasm`, передаёт `ArenaConfig` и вершины в `stage.ts`, вызывает `arena.free()`. |
| `client/src/renderer/stage.ts` | Мировой `Container` (3 кольца, Ядро, `hoverHex`) и привязка `pointermove` → `snap_to_hex`. |

## Текущий статус
- **Микрошаг A.2.3 завершён:** аксиальная сетка `(q, r)` в `stratio-core` и живая подсветка гекса под курсором работают.
- Следующий микрошаг — **A.2.4** (`ClientApp` с однократной загрузкой `BalanceConfig` + камера `База`: зум к курсору, пан с `allowVisionClamp` и возврат).
