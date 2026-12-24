/**
 * Минималистичный фоновый JSONL-логгер сети, сервера и клиента (`?dbg=1`).
 * Без флага `?dbg=1` (или `sessionStorage.stratio_dbg === "1"`) DOM, таймеры и подписки не создаются.
 * При активном флаге отображается единственная кнопка `Save log`, скачивающая `.jsonl` сессии.
 */
import type { ClientApp } from "../wasm-pkg/stratio_wasm";

const DBG_STORAGE_KEY = "stratio_dbg";
const SAMPLE_INTERVAL_MS = 1000;
const MAX_LOG_LINES = 10_000;
const EVENT_THROTTLE_MS = 500;
const MAX_CMD_TIMES = 64;

const CLIENT_FRAME_WARN_MS = 80;
const NET_GAP_WARN_MS = 150;
const SERVER_TICK_WARN_MS = 40;
const SERVER_TPS_WARN = 18.5;

export interface DebugOverlayHandle {
  onConnect(): void;
  onFrame(deltaMs: number): void;
  onPacketIn(bytesLen: number, changed: boolean, bufferedAmount: number, nowMs: number): void;
  onOutgoingCmd(bufferedAmount: number, nowMs: number): void;
  onDisconnect(reason?: string): void;
}

/** Проверяет включён ли отладочный логгер через URL-параметр `?dbg=1|0` или `sessionStorage`. */
export function isDebugEnabled(): boolean {
  const param = new URLSearchParams(window.location.search).get("dbg");
  if (param === "1") {
    sessionStorage.setItem(DBG_STORAGE_KEY, "1");
    return true;
  }
  if (param === "0") {
    sessionStorage.removeItem(DBG_STORAGE_KEY);
    return false;
  }
  return sessionStorage.getItem(DBG_STORAGE_KEY) === "1";
}

/** Монтирует кнопку `Save log` и запускает фоновую запись JSONL при `?dbg=1`, иначе возвращает `null`. */
export function mountDebugOverlay(engine: ClientApp): DebugOverlayHandle | null {
  if (!isDebugEnabled()) {
    return null;
  }

  const btn = document.createElement("button");
  btn.id = "dbg-save-btn";
  btn.type = "button";
  btn.textContent = "Save log";
  Object.assign(btn.style, {
    position: "fixed",
    left: "8px",
    top: "56px",
    zIndex: "9999",
    padding: "4px 8px",
    font: "11px/1.2 monospace",
    color: "#dbe7ff",
    background: "rgba(10, 14, 22, 0.72)",
    border: "1px solid rgba(148, 163, 184, 0.35)",
    borderRadius: "6px",
    cursor: "pointer",
  });
  document.body.appendChild(btn);

  const startMs = performance.now();
  const logLines: string[] = [];

  function pushLine(record: Record<string, unknown>): void {
    logLines.push(JSON.stringify(record));
    if (logLines.length > MAX_LOG_LINES) {
      logLines.splice(1, 1);
    }
  }

  pushLine({
    type: "meta",
    iso: new Date().toISOString(),
    ua: navigator.userAgent,
    screen: `${window.innerWidth}x${window.innerHeight}`,
    dpr: window.devicePixelRatio || 1,
    url: window.location.href,
  });

  // Состояние текущего 1-секундного окна.
  let windowStartMs = startMs;
  let hasPacket = false;
  let frameMaxMs = 0;
  let snapGapMaxMs = 0;
  let rttMaxMs = 0;
  let bytesIn = 0;
  let snapCount = 0;
  let skippedWindow = 0;

  let prevTick = 0;
  let prevSnapMs = 0;
  let prevAckSeq = 0;
  let prevRttMs = -1;
  let jitterMs = 0;
  let lastBufferedAmount = 0;
  let lastCmdAckMs = 0;
  const cmdSendTimes: number[] = [];

  let lastServerEventAt = -EVENT_THROTTLE_MS;
  let lastClientEventAt = -EVENT_THROTTLE_MS;

  function relMs(nowMs: number): number {
    return Math.round(nowMs - startMs);
  }

  function wallTime(): string {
    return formatTimeHHMMSSms(new Date());
  }

  btn.addEventListener("pointerdown", (e) => e.stopPropagation());
  btn.addEventListener("pointerup", (e) => e.stopPropagation());
  btn.addEventListener("click", (e) => {
    e.stopPropagation();
    const blob = new Blob([logLines.join("\n") + "\n"], {
      type: "application/x-ndjson;charset=utf-8",
    });
    const url = URL.createObjectURL(blob);
    const link = document.createElement("a");
    link.href = url;
    link.download = `stratio-dbg-${formatFileStamp(new Date())}.jsonl`;
    document.body.appendChild(link);
    link.click();
    link.remove();
    window.setTimeout(() => URL.revokeObjectURL(url), 1000);
  });

  document.addEventListener("visibilitychange", () => {
    pushLine({
      type: "event",
      ts: wallTime(),
      t: relMs(performance.now()),
      cat: "VISIBILITY",
      hidden: document.hidden,
    });
  });

  window.setInterval(() => {
    const nowMs = performance.now();
    const elapsedSec = Math.max(0.001, (nowMs - windowStartMs) / 1000);
    if (hasPacket) {
      const d = engine.net_debug();
      pushLine({
        type: "sample",
        t: relMs(nowMs),
        ts: wallTime(),
        srv: {
          tps: round1(d.server_tps),
          tick: d.server_tick,
          avg: round1(d.tick_avg_ms),
          max: round1(d.tick_max_ms),
          p1: round1(d.p1_ms),
          step: round1(d.step_ms),
          snap: round1(d.snap_ms),
          b: d.bases,
          d: d.drones,
          c: d.clients,
        },
        net: {
          rtt: d.rtt_ms,
          rtt_max: round1(rttMaxMs),
          jit: round1(jitterMs),
          hz: round1(snapCount / elapsedSec),
          gap_max: round1(snapGapMaxMs),
          skip: skippedWindow,
          kbps: round1(bytesIn / 1024 / elapsedSec),
          buf: lastBufferedAmount,
          ack: round1(lastCmdAckMs),
          pend: d.pending_cmds,
        },
        cli: {
          fps: round1(d.fps),
          frame_max: round1(frameMaxMs),
        },
      });
    }

    windowStartMs = nowMs;
    frameMaxMs = 0;
    snapGapMaxMs = 0;
    rttMaxMs = 0;
    bytesIn = 0;
    snapCount = 0;
    skippedWindow = 0;
  }, SAMPLE_INTERVAL_MS);

  return {
    onConnect(): void {
      pushLine({
        type: "event",
        ts: wallTime(),
        t: relMs(performance.now()),
        cat: "WS",
        state: "open",
        reason: undefined,
      });
    },

    onFrame(deltaMs: number): void {
      if (deltaMs > frameMaxMs) {
        frameMaxMs = deltaMs;
      }
      if (deltaMs > CLIENT_FRAME_WARN_MS) {
        const nowMs = performance.now();
        if (nowMs - lastClientEventAt >= EVENT_THROTTLE_MS) {
          lastClientEventAt = nowMs;
          const d = engine.net_debug();
          pushLine({
            type: "event",
            ts: wallTime(),
            t: relMs(nowMs),
            cat: "CLIENT",
            frame_ms: round1(deltaMs),
            fps: round1(d.fps),
            hidden: document.hidden,
          });
        }
      }
    },

    onPacketIn(bytesLen: number, _changed: boolean, bufferedAmount: number, nowMs: number): void {
      hasPacket = true;
      bytesIn += bytesLen;
      lastBufferedAmount = bufferedAmount;

      const d = engine.net_debug();
      if (d.server_tick !== prevTick) {
        const snapGapMs = prevSnapMs > 0 ? nowMs - prevSnapMs : 0;
        if (snapGapMs > snapGapMaxMs) {
          snapGapMaxMs = snapGapMs;
        }
        snapCount += 1;
        const skipped =
          prevTick > 0 && d.server_tick > prevTick ? d.server_tick - prevTick - 1 : 0;
        skippedWindow += skipped;
        const oldTick = prevTick;
        prevTick = d.server_tick;
        prevSnapMs = nowMs;

        if (snapGapMs > NET_GAP_WARN_MS || skipped > 0) {
          pushLine({
            type: "event",
            ts: wallTime(),
            t: relMs(nowMs),
            cat: "NET",
            gap_ms: round1(snapGapMs),
            skip: skipped,
            prev_tick: oldTick,
            tick: d.server_tick,
            buf: bufferedAmount,
            srv_max: round1(d.tick_max_ms),
            fps: round1(d.fps),
          });
        }
      }

      if (d.last_ack_seq > prevAckSeq) {
        const acked = d.last_ack_seq - prevAckSeq;
        let sentAt: number | undefined;
        for (let i = 0; i < acked; i += 1) {
          sentAt = cmdSendTimes.shift();
        }
        if (sentAt !== undefined) {
          lastCmdAckMs = Math.max(0, nowMs - sentAt);
        }
        prevAckSeq = d.last_ack_seq;
      }

      if (d.rtt_ms >= 0 && d.rtt_ms !== prevRttMs) {
        jitterMs =
          prevRttMs < 0 ? 0 : jitterMs * 0.75 + Math.abs(d.rtt_ms - prevRttMs) * 0.25;
        if (d.rtt_ms > rttMaxMs) {
          rttMaxMs = d.rtt_ms;
        }
        prevRttMs = d.rtt_ms;
      }

      if (
        (d.tick_max_ms > SERVER_TICK_WARN_MS ||
          (d.server_tps > 0 && d.server_tps < SERVER_TPS_WARN)) &&
        nowMs - lastServerEventAt >= EVENT_THROTTLE_MS
      ) {
        lastServerEventAt = nowMs;
        pushLine({
          type: "event",
          ts: wallTime(),
          t: relMs(nowMs),
          cat: "SERVER",
          tick_max: round1(d.tick_max_ms),
          p1: round1(d.p1_ms),
          step: round1(d.step_ms),
          snap: round1(d.snap_ms),
          tps: round1(d.server_tps),
          b: d.bases,
          d: d.drones,
          c: d.clients,
        });
      }
    },

    onOutgoingCmd(bufferedAmount: number, nowMs: number): void {
      cmdSendTimes.push(nowMs);
      if (cmdSendTimes.length > MAX_CMD_TIMES) {
        cmdSendTimes.shift();
      }
      lastBufferedAmount = bufferedAmount;
    },

    onDisconnect(reason?: string): void {
      prevTick = 0;
      prevSnapMs = 0;
      prevAckSeq = 0;
      cmdSendTimes.length = 0;
      pushLine({
        type: "event",
        ts: wallTime(),
        t: relMs(performance.now()),
        cat: "WS",
        state: "close",
        reason,
      });
    },
  };
}

function round1(value: number): number {
  return Math.round(value * 10) / 10;
}

function formatTimeHHMMSSms(date: Date): string {
  const hh = String(date.getHours()).padStart(2, "0");
  const mm = String(date.getMinutes()).padStart(2, "0");
  const ss = String(date.getSeconds()).padStart(2, "0");
  const ms = String(date.getMilliseconds()).padStart(3, "0");
  return `${hh}:${mm}:${ss}.${ms}`;
}

function formatFileStamp(date: Date): string {
  const yyyy = date.getFullYear();
  const mo = String(date.getMonth() + 1).padStart(2, "0");
  const dd = String(date.getDate()).padStart(2, "0");
  const hh = String(date.getHours()).padStart(2, "0");
  const mm = String(date.getMinutes()).padStart(2, "0");
  const ss = String(date.getSeconds()).padStart(2, "0");
  return `${yyyy}${mo}${dd}-${hh}${mm}${ss}`;
}
