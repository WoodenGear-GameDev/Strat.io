/**
 * Бинарный WebSocket-транспорт клиента: подключается к игровой ноде `stratio-game`,
 * не трогает DOM (`document.title` и баннеры управляются в `main.ts` через колбэки).
 * Опциональные URL-параметры для локального теста: `?name=Player1&ws=ws://127.0.0.1:8081/ws`.
 */
import type { ClientApp } from "../wasm-pkg/stratio_wasm";

const DEV_WS_URL = "ws://127.0.0.1:8081/ws";
const PING_INTERVAL_MS = 2000;

/** Опциональная конфигурация подключения (передаётся из лобби на шаге B.3.2c). */
export interface GameSocketConfig {
  wsUrl?: string;
  nickname?: string;
  joinToken?: string;
  pingIntervalMs?: number;
}

export interface SocketCallbacks {
  onReady(): void;
  onStatus(text: string | null): void;
  onTitle(title: string): void;
  onDisconnect(wasReady: boolean, reason?: string): void;
  onProtocolMismatch?: () => void;
  onDebugPacket?: (bytesLen: number, changed: boolean, bufferedAmount: number, nowMs: number) => void;
  onDebugOutgoing?: (bufferedAmount: number, nowMs: number) => void;
}

/** Управление открытым WebSocket-соединением. */
export interface GameSocketHandle {
  flushOutgoing: () => void;
  close: () => void;
}

export function connectGameSocket(
  engine: ClientApp,
  callbacks: SocketCallbacks,
  config?: GameSocketConfig,
): GameSocketHandle {
  const params = new URLSearchParams(window.location.search);
  const wsUrl = config?.wsUrl || params.get("ws") || defaultWsUrl();
  const nickname = config?.nickname || params.get("name") || `Player_${Math.floor(Math.random() * 900 + 100)}`;
  // В боевом режиме отправляем подписанный JWT из `POST /api/join`, в `?dev=1` — сырой ник.
  const joinToken = config?.joinToken || nickname;

  callbacks.onStatus(`Подключение к ${wsUrl}...`);
  const ws = new WebSocket(wsUrl);
  ws.binaryType = "arraybuffer";

  const flushOutgoing = (): void => {
    if (ws.readyState !== WebSocket.OPEN) {
      return;
    }
    for (let packet = engine.take_outgoing(); packet !== undefined; packet = engine.take_outgoing()) {
      ws.send(packet);
      if (ready) {
        callbacks.onDebugOutgoing?.(ws.bufferedAmount, performance.now());
      }
    }
  };

  let pingTimer: number | undefined;
  let ready = false;
  let lastError: string | undefined;

  ws.addEventListener("open", () => {
    engine.enable_online(nickname, joinToken);
    flushOutgoing();
    callbacks.onStatus(null);
    callbacks.onTitle(`Stratio | ${nickname}`);

    pingTimer = window.setInterval(() => {
      if (ws.readyState === WebSocket.OPEN) {
        ws.send(engine.build_ping_packet(performance.now() >>> 0));
      }
    }, config?.pingIntervalMs ?? PING_INTERVAL_MS);
  });

  ws.addEventListener("message", (event) => {
    if (!(event.data instanceof ArrayBuffer)) {
      return;
    }
    const changed = engine.on_server_packet(new Uint8Array(event.data), performance.now() >>> 0);
    callbacks.onDebugPacket?.(event.data.byteLength, changed, ws.bufferedAmount, performance.now());
    if (changed && !ready) {
      ready = true;
      callbacks.onReady();
    }
    const err = engine.take_last_error();
    if (err !== undefined) {
      lastError = err;
      console.warn("[stratio-ws]", err);
      callbacks.onTitle(`Stratio | ${err}`);
      if (err.includes("ProtocolMismatch")) {
        lastError = "Доступна новая версия игры — загружаем обновление...";
        callbacks.onStatus(lastError);
        callbacks.onProtocolMismatch?.();
      }
    } else {
      const rtt = engine.rtt_ms();
      if (rtt >= 0) {
        callbacks.onTitle(`Stratio | ${nickname} | ${rtt} ms`);
      }
    }
  });

  let closedManually = false;

  ws.addEventListener("close", () => {
    if (pingTimer !== undefined) {
      window.clearInterval(pingTimer);
    }
    engine.on_disconnect();
    callbacks.onDisconnect(ready, lastError);
    if (!closedManually && ready && !engine.ui_state().game_over) {
      callbacks.onStatus(`Нет связи с сервером (${wsUrl})`);
      callbacks.onTitle("Stratio (нет связи с stratio-game)");
    }
  });

  return {
    flushOutgoing,
    close: () => {
      closedManually = true;
      if (pingTimer !== undefined) {
        window.clearInterval(pingTimer);
      }
      ws.close();
    },
  };
}

/**
 * Выбирает дефолтный адрес WebSocket:
 * - в локальном `vite dev`/`preview` (`localhost:5173` или `127.0.0.1:5173`) — прямо на `stratio-game` (`:8081`);
 * - на VPS за обратным прокси (Nginx/Caddy) — на тот же хост по `/ws` с `wss:` на HTTPS или `ws:` на HTTP.
 */
function defaultWsUrl(): string {
  const { protocol, hostname, host, port } = window.location;
  if ((hostname === "127.0.0.1" || hostname === "localhost") && port === "5173") {
    return DEV_WS_URL;
  }
  const wsProto = protocol === "https:" ? "wss:" : "ws:";
  return `${wsProto}//${host}/ws`;
}
