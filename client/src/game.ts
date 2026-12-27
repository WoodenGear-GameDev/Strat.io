/**
 * Игровая сессия Stratio (лениво подгружаемый чанк):
 * инициализирует WASM, PixiJS v8, read-only миникарту, DOM-HUD и бинарный WebSocket.
 */
import { Application } from "pixi.js";
import { mountHudPanel } from "./hud";
import { createWasmHudActions } from "./hud/bridge";
import { mountDebugOverlay, type DebugOverlayHandle } from "./hud/debug_overlay";
import type { StartMatchPayload } from "./lobby";
import { joinGame } from "./lobby/api";
import { mountMinimap } from "./renderer/minimap";
import { mountStage } from "./renderer/stage";
import { connectLocalMatch, type LocalMatchHandle } from "./transport/local";
import { connectGameSocket, type GameSocketHandle, type SocketCallbacks } from "./transport/ws";
import initWasm, { ClientApp } from "./wasm-pkg/stratio_wasm";

const HUD_SYNC_INTERVAL_MS = 120;

export interface MatchLifecycleHooks {
  onReady?: () => void;
  onReturnToLobby?: (openRegister: boolean) => void;
  /** Возвращает `true`, если инициирована перезагрузка для применения обновления PWA. */
  onBeforeRespawn?: () => boolean;
  /** Вызывается при `ErrorCode::ProtocolMismatch` для принудительного обновления клиента. */
  onProtocolMismatch?: () => void;
}

interface GameRuntime {
  engine: ClientApp;
  stage: ReturnType<typeof mountStage>;
  minimap: ReturnType<typeof mountMinimap>;
  hudBridge: ReturnType<typeof mountHudPanel>;
  connBanner: HTMLDivElement;
  connText: HTMLSpanElement;
  hudRoot: HTMLDivElement;
  minimapWrap: HTMLDivElement;
  gameOverOverlay: HTMLDivElement;
  debugOverlay: DebugOverlayHandle | null;
}

let runtimePromise: Promise<GameRuntime> | null = null;
let runtime: GameRuntime | null = null;
let socket: GameSocketHandle | null = null;
let localMatch: LocalMatchHandle | null = null;
let inMatch = false;
let currentIsGuest = true;
let lastPayload: StartMatchPayload | null = null;
let lastHooks: MatchLifecycleHooks | undefined;
let respawning = false;

/** Запускает фоновую инициализацию WASM + PixiJS, пока игрок находится в лобби. */
export function preload(): void {
  void ensureRuntime();
}

/** Запускает матч и резолвится только после получения первого `WorldSnapshot` от сервера. */
export async function startMatch(
  payload?: StartMatchPayload,
  hooks?: MatchLifecycleHooks,
): Promise<void> {
  const rt = await ensureRuntime();
  socket?.close();
  socket = null;
  localMatch = null;
  lastPayload = payload ?? null;
  lastHooks = hooks;
  currentIsGuest = payload?.mode === "online" ? payload.isGuest : false;
  rt.stage.setOnOutgoing(flushOutgoing);

  await new Promise<void>((resolve, reject) => {
    let settled = false;
    const callbacks: SocketCallbacks = {
      onReady() {
        inMatch = true;
        rt.debugOverlay?.onConnect();
        syncAll();
        setMatchUiVisible(rt, true);
        rt.stage.setActive(true);
        hooks?.onReady?.();
        if (!settled) {
          settled = true;
          resolve();
        }
      },
      onStatus(status) {
        if (!inMatch) return;
        rt.connBanner.hidden = status === null;
        if (status !== null && rt.connText.textContent !== status) {
          rt.connText.textContent = status;
        }
      },
      onTitle(title) {
        if (document.title !== title) {
          document.title = title;
        }
      },
      onDisconnect(wasReady, reason) {
        rt.stage.resetFx();
        rt.debugOverlay?.onDisconnect(reason);
        if (!wasReady && !settled) {
          settled = true;
          reject(new Error(reason || "Не удалось подключиться к игровой ноде"));
        }
      },
      onProtocolMismatch() {
        hooks?.onProtocolMismatch?.();
      },
      ...(rt.debugOverlay
        ? {
            onDebugPacket: (bytesLen, changed, bufferedAmount, nowMs) =>
              rt.debugOverlay?.onPacketIn(bytesLen, changed, bufferedAmount, nowMs),
            onDebugOutgoing: (bufferedAmount, nowMs) =>
              rt.debugOverlay?.onOutgoingCmd(bufferedAmount, nowMs),
          }
        : {}),
    };

    if (payload?.mode === "local") {
      void connectLocalMatch(rt.engine, callbacks, {
        nickname: payload.nickname,
        freshWorld: payload.freshWorld,
      })
        .then((handle) => {
          localMatch = handle;
          socket = handle;
        })
        .catch((err) => {
          if (!settled) {
            settled = true;
            reject(err instanceof Error ? err : new Error("Не удалось запустить локальный мир"));
          }
        });
      return;
    }

    socket = connectGameSocket(
      rt.engine,
      callbacks,
      payload?.mode === "online"
        ? {
            wsUrl: payload.wsUrl,
            nickname: payload.nickname,
            joinToken: payload.joinToken,
            pingIntervalMs: rt.debugOverlay ? 1000 : undefined,
          }
        : rt.debugOverlay
          ? { pingIntervalMs: 1000 }
          : undefined,
    );
  });
}

function ensureRuntime(): Promise<GameRuntime> {
  if (!runtimePromise) {
    runtimePromise = initRuntime().then((rt) => {
      runtime = rt;
      return rt;
    });
  }
  return runtimePromise;
}

async function initRuntime(): Promise<GameRuntime> {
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
  const minimapWrap = document.getElementById("minimap-wrap") as HTMLDivElement;
  const minimapCanvas = document.getElementById("minimap") as HTMLCanvasElement;
  const gameOverOverlay = document.getElementById("gameover-overlay") as HTMLDivElement;
  btnReconnect.addEventListener("click", respawnMatch);

  const engine = new ClientApp(app.screen.width, app.screen.height);
  const debugOverlay = mountDebugOverlay(engine, app.canvas);
  if (debugOverlay !== null) {
    app.ticker.add((ticker) => debugOverlay.onFrame(ticker.deltaMS));
  }
  const arena = engine.arena_config();
  const stage = mountStage(app, engine, arena);
  if (debugOverlay !== null) {
    stage.setOnProfile((p) => debugOverlay.onFrameProfile(p));
  }
  stage.setActive(false);
  const minimap = mountMinimap(minimapCanvas, arena);
  stage.setOnHudDirty(syncAll);

  const hudBridge = mountHudPanel(
    createWasmHudActions(engine, flushOutgoing, syncAll, {
      onRespawn: respawnMatch,
      onGoLobby: () => returnToLobby(false),
      onRegisterFromGameOver: () => returnToLobby(true),
      isGuest: () => currentIsGuest,
    }),
  );

  window.setInterval(syncAll, HUD_SYNC_INTERVAL_MS);
  return {
    engine,
    stage,
    minimap,
    hudBridge,
    connBanner,
    connText,
    hudRoot,
    minimapWrap,
    gameOverOverlay,
    debugOverlay,
  };
}

function flushOutgoing(): void {
  socket?.flushOutgoing();
}

function syncAll(): void {
  if (!inMatch || !runtime) return;
  if (runtime.debugOverlay !== null) {
    const t0 = performance.now();
    runtime.minimap.draw(runtime.engine.minimap());
    const t1 = performance.now();
    runtime.hudBridge.sync(runtime.engine.ui_state());
    const t2 = performance.now();
    runtime.debugOverlay.onHudSync(t1 - t0, t2 - t1);
    return;
  }
  runtime.minimap.draw(runtime.engine.minimap());
  runtime.hudBridge.sync(runtime.engine.ui_state());
}

function setMatchUiVisible(rt: GameRuntime, visible: boolean): void {
  rt.hudRoot.classList.toggle("hidden", !visible);
  rt.minimapWrap.hidden = !visible;
  if (!visible) {
    rt.connBanner.hidden = true;
    rt.gameOverOverlay.hidden = true;
  }
}

function returnToLobby(openRegister: boolean): void {
  inMatch = false;
  runtime?.stage.setActive(false);
  socket?.close();
  socket = null;
  localMatch = null;
  if (runtime) setMatchUiVisible(runtime, false);
  lastHooks?.onReturnToLobby?.(openRegister);
}

function respawnMatch(): void {
  if (respawning) return;
  if (lastHooks?.onBeforeRespawn?.()) return;
  if (localMatch) {
    // В локальном режиме респавним игрока в тот же уже развитый живой мир.
    localMatch.respawn();
    return;
  }
  if (!lastPayload || lastPayload.mode !== "online") {
    void startMatch(undefined, lastHooks);
    return;
  }
  const prev = lastPayload;
  respawning = true;
  void joinGame(prev.isGuest ? prev.nickname : undefined)
    .then((join) =>
      startMatch(
        {
          mode: "online",
          wsUrl: join.ws_url,
          joinToken: join.join_token,
          nickname: prev.nickname,
          isGuest: prev.isGuest,
        },
        lastHooks,
      ),
    )
    .catch(() => returnToLobby(false))
    .finally(() => {
      respawning = false;
    });
}
