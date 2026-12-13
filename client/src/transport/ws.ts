/**
 * Бинарный WebSocket-транспорт клиента: всегда подключается к игровой ноде `stratio-game`.
 * Опциональные URL-параметры для локального теста: `?name=Player1&ws=ws://127.0.0.1:8081/ws`.
 */
import type { StageHandle } from "../renderer/stage";
import type { ClientApp } from "../wasm-pkg/stratio_wasm";

const DEFAULT_WS_URL = "ws://127.0.0.1:8081/ws";
const PING_INTERVAL_MS = 2000;

/**
 * Подключает клиента к `stratio-game` по бинарному WebSocket.
 * Возвращает колбэк `flushOutgoing()`, который сцена и кнопки вызывают после команд игрока.
 */
export function connectGameSocket(
  engine: ClientApp,
  stage: StageHandle,
  onStatus: (text: string | null) => void,
): () => void {
  const params = new URLSearchParams(window.location.search);
  const wsUrl = params.get("ws") || DEFAULT_WS_URL;
  const nickname = params.get("name") || `Player_${Math.floor(Math.random() * 900 + 100)}`;

  onStatus(`Подключение к ${wsUrl}...`);
  const ws = new WebSocket(wsUrl);
  ws.binaryType = "arraybuffer";

  const flushOutgoing = (): void => {
    if (ws.readyState !== WebSocket.OPEN) {
      return;
    }
    while (true) {
      const packet = engine.take_outgoing();
      if (packet === undefined) {
        break;
      }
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
    const bytes = new Uint8Array(event.data);
    const changed = engine.on_server_packet(bytes, performance.now() >>> 0);
    if (changed) {
      stage.applyCamera();
      stage.redrawBase();
    }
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
    stage.redrawBase();
    onStatus(`Нет связи с сервером (${wsUrl})`);
    document.title = "Stratio (нет связи с stratio-game)";
  });

  return flushOutgoing;
}
