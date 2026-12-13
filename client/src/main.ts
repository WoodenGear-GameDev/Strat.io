/**
 * Точка входа браузерного клиента Stratio.
 * Подключается к `stratio-game`, монтирует PixiJS v8, миникарту и DOM-HUD поверх `HudBridge` (120 мс).
 */
import { Application } from "pixi.js";
import { createWasmHudActions } from "./hud/bridge";
import { mountHudPanel } from "./hud/panel";
import { mountMinimap } from "./renderer/minimap";
import { mountStage } from "./renderer/stage";
import type { ArenaConfig, UiState } from "./renderer/types";
import { connectGameSocket } from "./transport/ws";
import initWasm, { ClientApp } from "./wasm-pkg/stratio_wasm";

const HUD_SYNC_INTERVAL_MS = 120;

void bootstrap();

async function bootstrap(): Promise<void> {
  await initWasm();

  const app = new Application();
  await app.init({
    background: "#0b0f17",
    antialias: true,
    resolution: Math.min(window.devicePixelRatio || 1, 2),
    autoDensity: true,
    resizeTo: window,
  });

  document.body.appendChild(app.canvas);

  const connBanner = document.getElementById("conn-banner") as HTMLDivElement;
  const connText = document.getElementById("conn-text") as HTMLSpanElement;
  const btnReconnect = document.getElementById("btn-reconnect") as HTMLButtonElement;
  btnReconnect.addEventListener("click", () => window.location.reload());

  const engine = new ClientApp(app.screen.width, app.screen.height);
  const stage = mountStage(app, engine);
  const flushOutgoing = connectGameSocket(engine, stage, (status) => {
    connBanner.hidden = status === null;
    if (status !== null && connText.textContent !== status) {
      connText.textContent = status;
    }
  });
  stage.setOnOutgoing(flushOutgoing);

  const arena = engine.arena_config() as ArenaConfig;
  const minimapCanvas = document.getElementById("minimap") as HTMLCanvasElement;
  const minimap = mountMinimap(minimapCanvas, engine, arena);

  let hudBridge: ReturnType<typeof mountHudPanel> | null = null;
  const syncAll = (): void => {
    minimap.draw();
    hudBridge?.sync(engine.ui_state() as UiState);
  };

  hudBridge = mountHudPanel(createWasmHudActions(engine, stage, flushOutgoing, syncAll));
  syncAll();
  window.setInterval(syncAll, HUD_SYNC_INTERVAL_MS);
}
