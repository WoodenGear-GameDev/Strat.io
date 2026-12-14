/**
 * Бинарный WebSocket-транспорт клиента: всегда подключается к игровой ноде `stratio-game`.
 * Опциональные URL-параметры для локального теста: `?name=Player1&ws=ws://127.0.0.1:8081/ws`.
 */
import type { ClientApp } from "../wasm-pkg/stratio_wasm";

const DEV_WS_URL = "ws://127.0.0.1:8081/ws";
const PING_INTERVAL_MS = 2000;

export function connectGameSocket(
  engine: ClientApp,
  onStatus: (text: string | null) => void,
): () => void {
  const params = new URLSearchParams(window.location.search);
  const wsUrl = params.get("ws") || defaultWsUrl();
  const nickname = params.get("name") || `Player_${Math.floor(Math.random() * 900 + 100)}`;

  onStatus(`Подключение к ${wsUrl}...`);
  const ws = new WebSocket(wsUrl);
  ws.binaryType = "arraybuffer";

  const flushOutgoing = (): void => {
    if (ws.readyState !== WebSocket.OPEN) {
      return;
    }
    for (let packet = engine.take_outgoing(); packet !== undefined; packet = engine.take_outgoing()) {
      ws.send(packet);
    }
  };

  let pingTimer: number | undefined;

  ws.addEventListener("open", () => {
    engine.enable_online(nickname);
    flushOutgoing();
    onStatus(null);
    document.title = `Stratio | ${nickname}`;

    pingTimer = window.setInterval(() => {
      if (ws.readyState === WebSocket.OPEN) {
        ws.send(engine.build_ping_packet(performance.now() >>> 0));
      }
    }, PING_INTERVAL_MS);
  });

  ws.addEventListener("message", (event) => {
    if (!(event.data instanceof ArrayBuffer)) {
      return;
    }
    engine.on_server_packet(new Uint8Array(event.data), performance.now() >>> 0);
    const err = engine.take_last_error();
    if (err !== undefined) {
      console.warn("[stratio-ws]", err);
      document.title = `Stratio | ${err}`;
    } else {
      const rtt = engine.rtt_ms();
      if (rtt >= 0) {
        document.title = `Stratio | ${nickname} | ${rtt} ms`;
      }
    }
  });

  ws.addEventListener("close", () => {
    if (pingTimer !== undefined) {
      window.clearInterval(pingTimer);
    }
    engine.on_disconnect();
    onStatus(`Нет связи с сервером (${wsUrl})`);
    document.title = "Stratio (нет связи с stratio-game)";
  });

  return flushOutgoing;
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
