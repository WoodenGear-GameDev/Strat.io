# Stratio — Правила для ИИ-агентов

Перед выполнением любой задачи прочитай этот файл. При необходимости архитектурных деталей или плана шага обращайся к `docs/architecture.md` и `docs/roadmap.md`.

## 1. Архитектурные границы (строго)

- **Граф зависимостей Rust:**
  - `stratio-protocol` — не зависит от других крейтов workspace.
  - `stratio-core` — зависит **только** от `stratio-protocol`. Запрещены: `tokio`, `wasm-bindgen`, сеть, файловый I/O, `SystemTime`, `Instant`, недетерминированный RNG. Время передаётся только через `dt: f32`.
  - `stratio-meta` — не зависит от `stratio-core` и `stratio-ai`. Единственный сервис с доступом к БД.
  - `stratio-game` — зависит от `stratio-protocol`, `stratio-core` (и позже `stratio-ai`). Доступ к БД запрещён.
  - `stratio-wasm` — единственный крейт, использующий `wasm-bindgen`. Зависит от `stratio-protocol` и `stratio-core`.
- **Толстый WASM + тонкий TS:** 100% игровой и клиентской логики (симуляция, валидация, предикт, интерполяция, камера, стейт-машина ввода) находится в Rust. В `client/src/` допустимы только `WebSocket`, проброс событий браузера, отрисовка плоских буферов в PixiJS v8 и обновление DOM-HUD.
- **Конфиг баланса:** все числовые параметры игры живут в `BalanceConfig` (`crates/stratio-protocol/src/config.rs`) и передаются в функции ядра по ссылке `&BalanceConfig`. Хардкод баланса в системах запрещён.

## 2. Запреты и качество кода

- **Без обхода проверок:** запрещены `#[allow(...)]`, `.unwrap()` и `.expect()` в сетевом и WASM-коде, `any`, `@ts-ignore`, `@ts-expect-error`, приведения `as unknown as`.
- **Без юнит-тестов по умолчанию:** не пиши и не поддерживай юнит-тесты, если об этом не попросили явно. Критические расчёты в `stratio-core` защищай через `debug_assert!` (`is_finite()`, неотрицательный HP, границы арены).
- **Компактность WASM:** не добавляй тяжёлые зависимости (`serde_json`, `regex`, `chrono`, полный `rand`) в `stratio-protocol`, `stratio-core` и `stratio-wasm`. Избегай `format!` и строковых ошибок в WASM — используй числовые `enum`. Предпочитай плоские `Vec` множеству разных `HashMap`.
- **Память WASM в TypeScript:** никогда не кешируй `Float32Array` поверх линейной памяти WASM между кадрами (при `memory.grow` буфер инвалидируется). Создавай view заново перед чтением: `new Float32Array(wasmMemory.buffer, ptr, len)`.
- **Подробные комментарии в коде:** пиши подробные комментарии на русском языке к модулям, структурам, функциям и нетривиальным блокам/строкам — поясняй, за что отвечает код и *почему* он написан именно так.
- **PixiJS v8:** используй строго API v8 (`await app.init()`, цепочки `.circle().fill()`, `ParticleContainer` v8). Перед правкой `client/src/render/` читай официальные инструкции в `node_modules/pixi.js/skills/`. Запрещён `graphics.clear()` каждый кадр для статичной геометрии.

## 3. Протокол работы и сдачи задачи

- **Область изменений (YAGNI):** реализуй только запрошенный подшаг из `docs/roadmap.md`. Не создавай пустые папки, заглушки и поля контрактов «на будущее».
- **Обязательный гейт проверки:** задача не считается выполненной, пока команда `node scripts/verify.mjs` не завершится с кодом выхода `0`:
  1. `cargo clippy --workspace --all-targets -- -D warnings`
  2. `wasm-pack build crates/stratio-wasm --dev --target web --out-dir ../../client/src/wasm`
  3. `pnpm --dir client exec tsc --noEmit`
- **Формат коммитов:** дроби изменения на атомарные коммиты по слоям с префиксами: `protocol:`, `core(grid):`, `core(economy):`, `core(combat):`, `game:`, `meta:`, `wasm:`, `client(render):`, `client(hud):`, `infra:`.