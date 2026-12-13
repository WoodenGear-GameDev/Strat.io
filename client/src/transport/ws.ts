/**
 * Бинарный WebSocket-транспорт клиента для подключения к `stratio-game` (`?dev=1`).
 * Опирается на docs/network_and_meta.md §1 и docs/roadmap.md (Этап A.4):
 * - без `?dev=1` клиент работает в локальной оффлайн-песочнице;
 * - с `?dev=1` (опционально `&name=Player1&ws=ws://127.0.0.1:8081/ws`) открывает бинарный WS,
 *   шлёт `Join`, выгружает исходящие пакеты из WASM и каждые 2 с меряет RTT.
 */
import type { StageHandle } from "../renderer/stage";
import type { ClientApp } from "../wasm-pkg/stratio_wasm";

const DEFAULT_DEV_WS_URL = "ws://127.0.0.1:8081/ws";
const PING_INTERVAL_MS = 2000;

/**
 * Если в URL задан `?dev=1`, подключает клиента к локальной игровой ноде `stratio-game`.
 * Возвращает колбэк `flushOutgoing()`, который сцена вызывает после действий игрока.
 */
export function connectDevSocket(engine: ClientApp, stage: StageHandle): () => void {
  const params = new URLSearchParams(window.location.search);
  if (params.get("dev") !== "1") {
    return () => {};
  }

  const wsUrl = params.get("ws") || DEFAULT_DEV_WS_URL;
  const nickname = params.get("name") || `Dev_${Math.floor(Math.random() * 900 + 100)}`;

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
    document.title = "Stratio (disconnected)";
  });

  return flushOutgoing;
}
