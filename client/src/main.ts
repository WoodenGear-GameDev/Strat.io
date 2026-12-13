/**
 * Точка входа браузерного клиента Stratio.
 * Опирается на docs/client_and_controls.md §1 (простой рендер PixiJS v8)
 * и docs/roadmap.md (Этап A.1 — базовое окно браузера).
 */
import { Application } from "pixi.js";
import { mountHud } from "./hud";
import { mountStage } from "./renderer/stage";
import { startMockTransport } from "./transport/mock";
import initWasm, { ClientApp } from "./wasm-pkg/stratio_wasm";

void bootstrap();

/** Инициализирует WASM-мост (или `?mock=1` без WASM/сервера) и запускает клиент. */
async function bootstrap(): Promise<void> {
  if (isMockMode()) {
    const mock = startMockTransport();
    mountHud(document.body, mock.bridge);
    return;
  }

  // Сначала загружаем бинарник .wasm — до этого вызывать конструкторы/функции Rust нельзя.
  await initWasm();

  const app = new Application();

  // В PixiJS v8 рендерер (WebGL/WebGPU) выбирается асинхронно через init():
  // - `resolution` поднимает внутренний буфер до HiDPI-экрана (кап 2x бережёт мобильный GPU);
  // - `autoDensity: true` оставляет логические координаты `app.screen` и `PointerEvent` в CSS-пикселях;
  // - `resizeTo: window` автоматически подстраивает размер канваса под окно.
  await app.init({
    background: "#0b0f17",
    antialias: true,
    resolution: Math.min(window.devicePixelRatio || 1, 2),
    autoDensity: true,
    resizeTo: window,
  });

  document.body.appendChild(app.canvas);

  // `ClientApp` живёт всё время работы вкладки: он 1 раз парсит `balance/world.toml`
  // и хранит состояние камеры `База` в памяти WASM.
  const engine = new ClientApp(app.screen.width, app.screen.height);
  mountStage(app, engine);
}

/** Проверяет наличие `?mock=1` в query-параметрах URL. */
function isMockMode(): boolean {
  return new URLSearchParams(window.location.search).get("mock") === "1";
}
