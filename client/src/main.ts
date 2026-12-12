/**
 * Точка входа браузерного клиента Stratio.
 * Опирается на docs/client_and_controls.md §1 (простой рендер PixiJS v8)
 * и docs/roadmap.md (Этап A.1 — базовое окно браузера).
 */
import { Application } from "pixi.js";

void bootstrap();

/** Поднимает полноэкранную сцену PixiJS v8 и монтирует её канвас в DOM. */
async function bootstrap(): Promise<void> {
  const app = new Application();

  // В PixiJS v8 рендерер (WebGL/WebGPU) выбирается асинхронно через init(),
  // а resizeTo: window автоматически подстраивает размер канваса под окно.
  await app.init({
    background: "#0b0f17",
    antialias: true,
    resizeTo: window,
  });

  document.body.appendChild(app.canvas);
}
