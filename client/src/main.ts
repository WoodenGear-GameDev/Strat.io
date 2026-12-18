/**
 * Точка входа браузерного клиента Stratio.
 * Подключается к `stratio-game`, монтирует PixiJS v8, read-only миникарту и DOM-HUD поверх `HudBridge`.
 */
import { Application } from "pixi.js";
import { mountHudPanel } from "./hud";
import { createWasmHudActions } from "./hud/bridge";
import { mountMinimap } from "./renderer/minimap";
import { mountStage } from "./renderer/stage";
import { connectGameSocket } from "./transport/ws";
import initWasm, { ClientApp } from "./wasm-pkg/stratio_wasm";

const HUD_SYNC_INTERVAL_MS = 120;

void bootstrap();

async function bootstrap(): Promise<void> {
  await initWasm();

  const app = new Application();
  await app.init({
    background: "#121316",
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
  const arena = engine.arena_config();
  const stage = mountStage(app, engine, arena);
  const minimapCanvas = document.getElementById("minimap") as HTMLCanvasElement;
  const minimap = mountMinimap(minimapCanvas, arena);

  const flushOutgoing = connectGameSocket(engine, {
    onStatus(status) {
      connBanner.hidden = status === null;
      if (status !== null && connText.textContent !== status) {
        connText.textContent = status;
      }
    },
    onTitle(title) {
      if (document.title !== title) {
        document.title = title;
      }
    },
    onDisconnect() {
      stage.resetFx();
    },
  });
  stage.setOnOutgoing(flushOutgoing);

  let hudBridge: ReturnType<typeof mountHudPanel> | null = null;
  const syncAll = (): void => {
    minimap.draw(engine.minimap());
    hudBridge?.sync(engine.ui_state());
  };

  stage.setOnHudDirty(syncAll);
  hudBridge = mountHudPanel(createWasmHudActions(engine, flushOutgoing, syncAll));
  syncAll();
  window.setInterval(syncAll, HUD_SYNC_INTERVAL_MS);
}
