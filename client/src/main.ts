/**
 * Точка входа браузерного клиента Stratio.
 * По умолчанию открывает лобби (`?dev=1` — прямой вход в матч), затем монтирует PixiJS v8,
 * read-only миникарту и DOM-HUD поверх `HudBridge`.
 */
import { Application } from "pixi.js";
import { mountHudPanel } from "./hud";
import { createWasmHudActions } from "./hud/bridge";
import { mountLobby, type LobbyHandle, type StartMatchPayload } from "./lobby";
import { joinGame } from "./lobby/api";
import { mountMinimap } from "./renderer/minimap";
import { mountStage } from "./renderer/stage";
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
  const arena = engine.arena_config();
  const stage = mountStage(app, engine, arena);
  const minimap = mountMinimap(minimapCanvas, arena);

  let socket: GameSocketHandle | null = null;
  let inMatch = false;
  let currentIsGuest = true;
  let lastMatchPayload: StartMatchPayload | null = null;
  let respawning = false;
  let hudBridge: ReturnType<typeof mountHudPanel> | null = null;
  let lobby: LobbyHandle | null = null;

  const flushOutgoing = (): void => socket?.flushOutgoing();
  const syncAll = (): void => {
    if (!inMatch) return;
    minimap.draw(engine.minimap());
    hudBridge?.sync(engine.ui_state());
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
    lastMatchPayload = payload ?? null;
    currentIsGuest = payload?.isGuest ?? true;
    setMatchUiVisible(true);
    lobby?.hide();

    socket = connectGameSocket(
      engine,
      {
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

  const respawnMatch = (): void => {
    if (respawning) return;
    if (!lastMatchPayload) {
      startMatch();
      return;
    }
    const prev = lastMatchPayload;
    respawning = true;
    void joinGame(prev.isGuest ? prev.nickname : undefined)
      .then((join) => {
        startMatch({
          wsUrl: join.ws_url,
          joinToken: join.join_token,
          nickname: prev.nickname,
          isGuest: prev.isGuest,
        });
      })
      .catch(() => {
        returnToLobby(false);
      })
      .finally(() => {
        respawning = false;
      });
  };

  stage.setOnHudDirty(syncAll);
  hudBridge = mountHudPanel(
    createWasmHudActions(engine, flushOutgoing, syncAll, {
      onRespawn: respawnMatch,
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
