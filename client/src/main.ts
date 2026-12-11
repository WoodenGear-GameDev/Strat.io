/**
 * Точка входа тонкого TypeScript-клиента Stratio (`docs/client_and_controls.md`).
 * Инициализирует PixiJS v8 сцену и подключает `HudBridge` (`?mock=1` или WASM).
 */

import { Application } from "pixi.js";
import { HudBridge, createNoopHudActions } from "./hud/bridge";
import { mountDraftHud } from "./hud/index";
import { startMockTransport } from "./transport/mock";

async function bootstrap(): Promise<void> {
  const arenaRoot = document.getElementById("arena-root");
  if (!arenaRoot) {
    throw new Error("Не найден контейнер #arena-root");
  }

  const app = new Application();
  await app.init({
    resizeTo: arenaRoot,
    backgroundColor: 0x0b1020,
    antialias: true,
    resolution: Math.min(window.devicePixelRatio || 1, 2),
    autoDensity: true,
  });
  arenaRoot.appendChild(app.canvas);

  const bridge = new HudBridge(createNoopHudActions());
  mountDraftHud(bridge);

  const params = new URLSearchParams(window.location.search);
  if (params.get("mock") === "1") {
    startMockTransport(bridge);
  }
}

void bootstrap();
