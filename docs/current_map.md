# Живая карта текущего кода

> Обновляется на Шаге 4 каждого микрошага (см. `AGENTS.md` §3). Жёсткий лимит файла — **60 строк**.

## Точка входа
- Клиент: `client/index.html` → `client/src/main.ts` (`cd client && npm run dev` → `http://127.0.0.1:5173`).
- Проверка и сборка WASM + клиента: `node scripts/verify.mjs`.

## Сквозная цепочка исполнения
- `node scripts/verify.mjs` → `cargo check --workspace` → `cargo check wasm32` → `wasm-pack build` (генерирует `client/src/wasm-pkg/`) → `tsc --noEmit` + `vite build`.
- Браузер: `client/index.html` → `client/src/main.ts` (`bootstrap()`) → `await initWasm()` → `PIXI.Application` (`await app.init`) → `unit_hex_vertices()` (`crates/stratio-wasm/src/lib.rs`) → `mountStage()` (`client/src/renderer/stage.ts`: рисует гекс и держит его в центре окна при ресайзе).

## Живые файлы в репозитории

| Файл | Зачем существует прямо сейчас |
| :--- | :--- |
| `rust-toolchain.toml` | Фиксирует канал Rust (`stable`) и таргет `wasm32-unknown-unknown`. |
| `Cargo.toml` | Корневой Rust-воркспейс (`crates/stratio-wasm`). |
| `scripts/verify.mjs` | Адаптивный гейт сборки (`cargo check`, `wasm-pack`, `tsc`, `vite build`). |
| `crates/stratio-wasm/Cargo.toml` | WASM-крейт (`edition = "2024"`, `cdylib`, `wasm-bindgen`). |
| `crates/stratio-wasm/src/lib.rs` | Экспортирует `unit_hex_vertices()` (6 вершин единичного pointy-top гекса) в TS. |
| `client/package.json` | Зависимости клиента (`pixi.js` v8, `vite`, `typescript`) и скрипты `dev`/`build`/`preview`. |
| `client/tsconfig.json` | Строгие настройки TypeScript для `client/src/`. |
| `client/index.html` | Полноэкранная страница клиента (`touch-action: none` на `canvas`), грузит `/src/main.ts`. |
| `client/src/main.ts` | Загружает `stratio-wasm`, поднимает PixiJS v8 и передаёт вершины гекса в `stage.ts`. |
| `client/src/renderer/stage.ts` | Рисует базовый гекс через `PIXI.Graphics` и держит его в центре при ресайзе окна. |

## Текущий статус
- **Этап A.1 полностью завершён (A.1.1–A.1.3):** живое окно браузера с PixiJS v8, рабочий мост `stratio-wasm` и отрисовка pointy-top гекса в центре экрана.
- Следующий этап — **Этап A.2** (`crates/stratio-core/`, `balance/world.toml`, 3 кольца, аксиальная сетка, камера `База`, `PointerEvent` + хоткеи).
