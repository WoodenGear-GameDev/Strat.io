/**
 * Точка входа браузерного клиента Stratio.
 * Опирается на docs/client_and_controls.md §1 (простой рендер PixiJS v8)
 * и docs/roadmap.md (Этап A.1 — базовое окно браузера).
 */
import { Application } from "pixi.js";
import { mountStage } from "./renderer/stage";
import initWasm, { hex_size, unit_hex_vertices } from "./wasm-pkg/stratio_wasm";

void bootstrap();

/** Инициализирует WASM-мост, поднимает сцену PixiJS v8 и рисует базовый гекс. */
async function bootstrap(): Promise<void> {
  // Сначала загружаем бинарник .wasm — до этого вызывать функции из Rust нельзя.
  await initWasm();

  const app = new Application();

  // В PixiJS v8 рендерер (WebGL/WebGPU) выбирается асинхронно через init(),
  // а resizeTo: window автоматически подстраивает размер канваса под окно.
  await app.init({
    background: "#0b0f17",
    antialias: true,
    resizeTo: window,
  });

  document.body.appendChild(app.canvas);
  mountStage(app, unit_hex_vertices(), hex_size());
}
