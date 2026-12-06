// Изолированный транспортный слой клиента (см. docs/architecture.md, раздел 4).
// Вся работа с WebSocket и симуляцией задержки `?lag=N` скрыта здесь,
// чтобы ядро WASM и рендер ничего не знали о конкретном транспорте.

export interface NetCallbacks {
  onOpen: () => void;
  onBytes: (bytes: Uint8Array) => void;
}

export class GameNet {
  private readonly socket: WebSocket;
  // Задержка в одну сторону (мс): `?lag=200` делим пополам (100 мс туда + 100 мс обратно).
  private readonly oneWayLagMs: number;
  private closed = false;

  constructor(callbacks: NetCallbacks) {
    const params = new URLSearchParams(window.location.search);
    const rawLag = Number(params.get("lag") ?? "0");
    const totalLagMs = Number.isFinite(rawLag) && rawLag > 0 ? rawLag : 0;
    this.oneWayLagMs = totalLagMs * 0.5;

    const wsUrl = resolveWsUrl(params.get("ws"));
    this.socket = new WebSocket(wsUrl);
    // Получаем бинарные фреймы напрямую как ArrayBuffer без конвертации через Blob.
    this.socket.binaryType = "arraybuffer";

    this.socket.addEventListener("open", () => {
      callbacks.onOpen();
    });

    this.socket.addEventListener("message", (event: MessageEvent) => {
      if (!(event.data instanceof ArrayBuffer)) {
        return;
      }
      const bytes = new Uint8Array(event.data);
      if (this.oneWayLagMs > 0) {
        window.setTimeout(() => {
          if (!this.closed) {
            callbacks.onBytes(bytes);
          }
        }, this.oneWayLagMs);
      } else {
        callbacks.onBytes(bytes);
      }
    });

    this.socket.addEventListener("close", () => {
      this.closed = true;
    });
  }

  // Отправка бинарного пакета на сервер (с опциональной искусственной задержкой `?lag=N`).
  send(bytes: Uint8Array): void {
    if (this.closed || this.socket.readyState !== WebSocket.OPEN) {
      return;
    }
    // `.slice()` гарантирует обычный `Uint8Array<ArrayBuffer>` (не `SharedArrayBuffer`),
    // что требуется строгой типизацией `WebSocket.send` в TypeScript 5.7+,
    // и одновременно защищает буфер от перезаписи до срабатывания таймера `?lag=N`.
    const payload = bytes.slice();
    if (this.oneWayLagMs > 0) {
      window.setTimeout(() => {
        if (!this.closed && this.socket.readyState === WebSocket.OPEN) {
          this.socket.send(payload);
        }
      }, this.oneWayLagMs);
    } else {
      this.socket.send(payload);
    }
  }
}

// Вычисляет адрес WebSocket-сервера: явный `?ws=...` или `/ws` на текущем хосте
// (в dev-режиме проксируется через Vite, в проде — через обратный прокси).
function resolveWsUrl(explicitUrl: string | null): string {
  if (explicitUrl && explicitUrl.length > 0) {
    return explicitUrl;
  }
  const protocol = window.location.protocol === "https:" ? "wss:" : "ws:";
  return `${protocol}//${window.location.host}/ws`;
}
