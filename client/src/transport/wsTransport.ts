export class WsTransport {
  private ws: WebSocket | null = null;
  private connectionId = 0;
  private messageHandler: ((data: Uint8Array) => void) | null = null;
  private openHandler: (() => void) | null = null;
  private closeHandler: ((ev: CloseEvent) => void) | null = null;
  private sendHandler: ((data: Uint8Array) => void) | null = null;

  connect(url: string): void {
    this.close();
    const id = ++this.connectionId;
    const ws = new WebSocket(url);
    ws.binaryType = "arraybuffer";

    ws.onopen = () => {
      if (this.connectionId !== id || this.ws !== ws) return;
      this.openHandler?.();
    };

    ws.onmessage = (ev: MessageEvent) => {
      if (this.connectionId !== id || this.ws !== ws) return;
      if (ev.data instanceof ArrayBuffer) {
        this.messageHandler?.(new Uint8Array(ev.data));
      }
    };

    ws.onclose = (ev: CloseEvent) => {
      if (this.connectionId !== id || this.ws !== ws) return;
      this.ws = null;
      this.closeHandler?.(ev);
    };

    this.ws = ws;
  }

  send(data: Uint8Array): boolean {
    if (this.ws && this.ws.readyState === WebSocket.OPEN) {
      this.ws.send(data);
      this.sendHandler?.(data);
      return true;
    }
    return false;
  }

  onSend(handler: (data: Uint8Array) => void): void {
    this.sendHandler = handler;
  }

  onMessage(handler: (data: Uint8Array) => void): void {
    this.messageHandler = handler;
  }

  onOpen(handler: () => void): void {
    this.openHandler = handler;
  }

  onClose(handler: (ev: CloseEvent) => void): void {
    this.closeHandler = handler;
  }

  close(): void {
    this.connectionId++;
    const ws = this.ws;
    this.ws = null;
    if (ws) {
      ws.onopen = null;
      ws.onmessage = null;
      ws.onclose = null;
      ws.close();
    }
  }
}
