# Живая карта текущего кода

> Обновляется на Шаге 4 каждого микрошага (см. `AGENTS.md` §3). Жёсткий лимит файла — **60 строк**.

## Точка входа
- Клиент: `client/index.html` → `client/src/main.ts` (`cd client && npm run dev` → `http://127.0.0.1:5173`).
- Проверка сборки: `node scripts/verify.mjs`.

## Сквозная цепочка исполнения
- Браузер открывает `client/index.html` → загружает модуль `client/src/main.ts` → `bootstrap()` создаёт `PIXI.Application` (`await app.init({ resizeTo: window, ... })`) и монтирует `app.canvas` в `document.body`.
- `node scripts/verify.mjs` → прогоняет `tsc --noEmit` + `vite build` в `client/` (Rust-проверки пропускаются, пока нет `Cargo.toml`).

## Живые файлы в репозитории

| Файл | Зачем существует прямо сейчас |
| :--- | :--- |
| `rust-toolchain.toml` | Фиксирует канал Rust (`stable`) и таргет `wasm32-unknown-unknown`. |
| `scripts/verify.mjs` | Адаптивный гейт проверки сборки (пропускает ещё не созданные части). |
| `client/package.json` | Зависимости клиента (`pixi.js` v8, `vite`, `typescript`) и скрипты `dev`/`build`/`preview`. |
| `client/tsconfig.json` | Строгие настройки TypeScript для `client/src/`. |
| `client/index.html` | Полноэкранная страница клиента (`touch-action: none` на `canvas`), грузит `/src/main.ts`. |
| `client/src/main.ts` | Инициализирует пустую сцену PixiJS v8 на весь экран и монтирует `<canvas>` в DOM. |

## Текущий статус
- **Микрошаг A.1.1 завершён:** есть живое окно браузера с PixiJS v8 и зелёный `verify.mjs`.
- Следующий микрошаг — **A.1.2** (минимальный крейт `crates/stratio-wasm/` с экспортом через `wasm-bindgen` и вызовом из `client/`).
