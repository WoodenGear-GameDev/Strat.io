/**
 * Точка входа браузерного клиента Stratio.
 * Подключается к `stratio-game`, монтирует PixiJS v8, миникарту и DOM-HUD поверх `HudBridge` (120 мс).
 */
import { Application } from "pixi.js";
import { mountHudPanel } from "./hud";
import { createWasmHudActions } from "./hud/bridge";
import { mountLobby, type LobbyHandle, type StartMatchPayload } from "./lobby";
import { mountMinimap } from "./renderer/minimap";
import { mountStage } from "./renderer/stage";
import type { ArenaConfig, UiState } from "./renderer/types";
import { connectGameSocket, type GameSocketHandle } from "./transport/ws";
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
  const hudRoot = document.getElementById("hud-root") as HTMLDivElement;
  const minimapCanvas = document.getElementById("minimap") as HTMLCanvasElement;
  const gameOverOverlay = document.getElementById("gameover-overlay") as HTMLDivElement;
  btnReconnect.addEventListener("click", () => window.location.reload());

  const engine = new ClientApp(app.screen.width, app.screen.height);
  const stage = mountStage(app, engine);
  const arena = engine.arena_config() as ArenaConfig;
  const minimap = mountMinimap(minimapCanvas, engine, arena);

  let socket: GameSocketHandle | null = null;
  let inMatch = false;
  let currentIsGuest = true;
  let hudBridge: ReturnType<typeof mountHudPanel> | null = null;
  let lobby: LobbyHandle | null = null;

  const flushOutgoing = (): void => socket?.flushOutgoing();
  const syncAll = (): void => {
    if (!inMatch) return;
    minimap.draw();
    hudBridge?.sync(engine.ui_state() as UiState);
  };

  const setMatchUiVisible = (visible: boolean): void => {
    hudRoot.classList.toggle("hidden", !visible);
    minimapCanvas.hidden = !visible;
    if (!visible) {
      connBanner.hidden = true;
      gameOverOverlay.hidden = true;
    }
  };

  const startMatch = (payload?: StartMatchPayload): void => {
    socket?.close();
    inMatch = true;
    currentIsGuest = payload?.isGuest ?? true;
    setMatchUiVisible(true);
    lobby?.hide();

    socket = connectGameSocket(
      engine,
      (status) => {
        connBanner.hidden = status === null;
        if (status !== null && connText.textContent !== status) {
          connText.textContent = status;
        }
      },
      payload
        ? { wsUrl: payload.wsUrl, nickname: payload.nickname, joinToken: payload.joinToken }
        : undefined,
    );
    stage.setOnOutgoing(flushOutgoing);
    syncAll();
  };

  const returnToLobby = (openRegister: boolean): void => {
    inMatch = false;
    socket?.close();
    socket = null;
    setMatchUiVisible(false);
    lobby?.show(openRegister);
  };

  hudBridge = mountHudPanel(
    createWasmHudActions(engine, flushOutgoing, syncAll, {
      onGoLobby: () => returnToLobby(false),
      onRegisterFromGameOver: () => returnToLobby(true),
      isGuest: () => currentIsGuest,
    }),
  );

  const isDevBypass = new URLSearchParams(window.location.search).get("dev") === "1";
  if (isDevBypass) {
    startMatch();
  } else {
    setMatchUiVisible(false);
    lobby = mountLobby(document.body, { onStartMatch: startMatch });
  }

  window.setInterval(syncAll, HUD_SYNC_INTERVAL_MS);
}
