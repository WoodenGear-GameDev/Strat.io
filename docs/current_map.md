# Живая карта текущего кода

> Обновляется на Шаге 4 каждого микрошага (см. `AGENTS.md` §3). Жёсткий лимит файла — **60 строк**.

## Точка входа
- Клиент: `client/index.html` → `client/src/main.ts` (`cd client && npm run dev` → `http://127.0.0.1:5173`).
- Проверка и сборка WASM + клиента: `node scripts/verify.mjs`.

## Сквозная цепочка исполнения
- `node scripts/verify.mjs` → `cargo check --workspace` → `cargo check wasm32` → `wasm-pack build` (генерирует `client/src/wasm-pkg/`) → `tsc --noEmit` + `vite build`.
- Браузер: `client/index.html` → `client/src/main.ts` (`bootstrap()`) → `await initWasm()` → `engine_ready()` (`crates/stratio-wasm/src/lib.rs`) → `PIXI.Application` (`await app.init`) → `app.canvas` в DOM.

## Живые файлы в репозитории

| Файл | Зачем существует прямо сейчас |
| :--- | :--- |
| `rust-toolchain.toml` | Фиксирует канал Rust (`stable`) и таргет `wasm32-unknown-unknown`. |
| `Cargo.toml` | Корневой Rust-воркспейс (`crates/stratio-wasm`). |
| `scripts/verify.mjs` | Адаптивный гейт сборки (`cargo check`, `wasm-pack`, `tsc`, `vite build`). |
| `crates/stratio-wasm/Cargo.toml` | WASM-крейт (`edition = "2024"`, `cdylib`, `wasm-bindgen`). |
| `crates/stratio-wasm/src/lib.rs` | Экспортирует `engine_ready()` через `#[wasm_bindgen]` в TS. |
| `client/package.json` | Зависимости клиента (`pixi.js` v8, `vite`, `typescript`) и скрипты `dev`/`build`/`preview`. |
| `client/tsconfig.json` | Строгие настройки TypeScript для `client/src/`. |
| `client/index.html` | Полноэкранная страница клиента (`touch-action: none` на `canvas`), грузит `/src/main.ts`. |
| `client/src/main.ts` | Загружает `stratio-wasm`, вызывает `engine_ready()`, поднимает сцену PixiJS v8. |

## Текущий статус
- **Микрошаг A.1.2 завершён:** сквозная связка Rust → WASM → TypeScript → PixiJS v8 работает, все 4 проверки `verify.mjs` зелёные.
- Следующий микрошаг — **A.1.3** (отрисовка базового гекса в центре экрана в `client/src/renderer/stage.ts` по геометрии из `stratio-wasm`).
