/**
 * Скрытый отладочный оверлей сети, сервера и клиента (`?dbg=1`).
 * Показывает 3 строки метрик (SRV / NET / CLI) и кольцевой буфер последних 5 аномалий,
 * разделяя виновника лагов (Server CPU / Network & TCP HoL / Client Frame).
 * Без флага `?dbg=1` (или `sessionStorage.stratio_dbg === "1"`) DOM не создаётся.
 */
import type { ClientApp } from "../wasm-pkg/stratio_wasm";

const DBG_STORAGE_KEY = "stratio_dbg";
const RENDER_INTERVAL_MS = 250;
const WINDOW_MS = 2000;
const ANOMALY_LIMIT = 5;
const ANOMALY_THROTTLE_MS = 1000;
const MAX_CMD_TIMES = 64;

const CLIENT_FRAME_WARN_MS = 80;
const NET_GAP_WARN_MS = 150;
const SERVER_TICK_WARN_MS = 40;
const SERVER_TPS_WARN = 18.5;

type AnomalyCategory = "SERVER" | "NET" | "CLIENT";

export interface DebugOverlayHandle {
  onFrame(deltaMs: number): void;
  onPacketIn(bytesLen: number, changed: boolean, bufferedAmount: number, nowMs: number): void;
  onOutgoingCmd(bufferedAmount: number, nowMs: number): void;
  onDisconnect(): void;
}

/** Проверяет включён ли отладочный оверлей через URL-параметр `?dbg=1|0` или `sessionStorage`. */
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

/** Монтирует компактный оверлей `#dbg-overlay`, если включён `?dbg=1`, иначе возвращает `null`. */
export function mountDebugOverlay(engine: ClientApp): DebugOverlayHandle | null {
  if (!isDebugEnabled()) {
    return null;
  }

  const root = document.createElement("div");
  root.id = "dbg-overlay";
  Object.assign(root.style, {
    position: "fixed",
    left: "8px",
    top: "56px",
    zIndex: "9999",
    font: "11px/1.35 monospace",
    background: "rgba(10, 14, 22, 0.82)",
    borderRadius: "6px",
    padding: "6px 8px",
    color: "#dbe7ff",
    pointerEvents: "none",
    whiteSpace: "pre",
    maxWidth: "calc(100vw - 16px)",
  });

  const header = document.createElement("div");
  Object.assign(header.style, {
    display: "flex",
    alignItems: "center",
    justifyContent: "space-between",
    gap: "8px",
    marginBottom: "3px",
  });

  const title = document.createElement("span");
  title.textContent = "DBG";
  title.style.opacity = "0.75";

  const btnGroup = document.createElement("span");
  Object.assign(btnGroup.style, {
    display: "inline-flex",
    gap: "4px",
  });

  const btnCopy = makeHeaderButton("Copy");
  const btnToggle = makeHeaderButton("—");

  const body = document.createElement("div");
  const metricsPre = document.createElement("div");
  const anomaliesDiv = document.createElement("div");
  anomaliesDiv.style.marginTop = "4px";
  anomaliesDiv.style.color = "#ffbe76";
  body.append(metricsPre, anomaliesDiv);

  btnGroup.append(btnCopy, btnToggle);
  header.append(title, btnGroup);
  root.append(header, body);
  document.body.appendChild(root);

  let collapsed = false;
  let lastMetricsText = "";
  let copyResetTimer: number | undefined;

  // Скользящее 2-секундное окно для пиков и скоростей.
  let windowStartMs = performance.now();
  let frameMaxMs = 0;
  let snapGapMaxMs = 0;
  let rttMaxMs = 0;
  let bytesIn = 0;
  let snapCount = 0;
  let skippedWindow = 0;

  let snapHz = 0;
  let kbps = 0;
  let dispSnapGapMaxMs = 0;
  let dispSkipped = 0;
  let dispFrameMaxMs = 0;
  let dispRttMaxMs = 0;

  let prevTick = 0;
  let prevSnapMs = 0;
  let prevAckSeq = 0;
  let prevRttMs = -1;
  let jitterMs = 0;
  let lastBufferedAmount = 0;
  let lastCmdAckMs = 0;
  const cmdSendTimes: number[] = [];

  const anomalies: string[] = [];
  const lastAnomalyAt: Record<AnomalyCategory, number> = {
    SERVER: 0,
    NET: 0,
    CLIENT: 0,
  };

  function recordAnomaly(category: AnomalyCategory, details: string, nowMs: number): void {
    if (nowMs - lastAnomalyAt[category] < ANOMALY_THROTTLE_MS) {
      return;
    }
    lastAnomalyAt[category] = nowMs;
    const d = engine.net_debug();
    const stamp = formatTimeHHMMSS(new Date());
    const line = `${stamp} [${category}] ${details} | srv=${d.tick_max_ms.toFixed(1)}ms fps=${Math.round(d.fps)}`;
    anomalies.push(line);
    if (anomalies.length > ANOMALY_LIMIT) {
      anomalies.shift();
    }
  }

  function render(): void {
    const nowMs = performance.now();
    const elapsedMs = nowMs - windowStartMs;
    if (elapsedMs >= WINDOW_MS) {
      const elapsedSec = elapsedMs / 1000;
      snapHz = snapCount / elapsedSec;
      kbps = bytesIn / 1024 / elapsedSec;
      dispSnapGapMaxMs = snapGapMaxMs;
      dispSkipped = skippedWindow;
      dispFrameMaxMs = frameMaxMs;
      dispRttMaxMs = rttMaxMs;

      windowStartMs = nowMs;
      frameMaxMs = 0;
      snapGapMaxMs = 0;
      rttMaxMs = 0;
      bytesIn = 0;
      snapCount = 0;
      skippedWindow = 0;
    }

    const d = engine.net_debug();
    const rttShown = d.rtt_ms >= 0 ? d.rtt_ms : Math.round(dispRttMaxMs);
    const gapShown = Math.round(Math.max(dispSnapGapMaxMs, snapGapMaxMs));
    const frameShown = Math.round(Math.max(dispFrameMaxMs, frameMaxMs));
    const skipShown = dispSkipped + skippedWindow;

    const lineSrv =
      `SRV  TPS ${d.server_tps.toFixed(1)} | tick ${d.tick_avg_ms.toFixed(1)}/${d.tick_max_ms.toFixed(1)}ms ` +
      `(p1 ${d.p1_ms.toFixed(1)} st ${d.step_ms.toFixed(1)} sn ${d.snap_ms.toFixed(1)}) | ` +
      `${d.bases}b ${d.drones}d ${d.clients}c`;

    const lineNet =
      `NET  RTT ${rttShown}ms (±${Math.round(jitterMs)}) | ` +
      `snap ${snapHz.toFixed(1)}/s gap ${gapShown}ms skip ${skipShown} | ` +
      `${kbps.toFixed(1)} KB/s | buf ${lastBufferedAmount}B | ack ${Math.round(lastCmdAckMs)}ms`;

    const lineCli = `CLI  FPS ${Math.round(d.fps)} | frame max ${frameShown}ms | pend ${d.pending_cmds}`;

    const nextText = `${lineSrv}\n${lineNet}\n${lineCli}`;
    lastMetricsText = nextText;
    if (metricsPre.textContent !== nextText) {
      metricsPre.textContent = nextText;
    }

    const nextAnomalies = anomalies.join("\n");
    if (anomaliesDiv.textContent !== nextAnomalies) {
      anomaliesDiv.textContent = nextAnomalies;
    }
    anomaliesDiv.style.display = nextAnomalies ? "block" : "none";
  }

  btnToggle.addEventListener("pointerdown", (e) => e.stopPropagation());
  btnToggle.addEventListener("click", (e) => {
    e.stopPropagation();
    collapsed = !collapsed;
    body.style.display = collapsed ? "none" : "block";
    btnToggle.textContent = collapsed ? "+" : "—";
  });

  btnCopy.addEventListener("pointerdown", (e) => e.stopPropagation());
  btnCopy.addEventListener("click", (e) => {
    e.stopPropagation();
    const sections = [lastMetricsText];
    if (anomalies.length > 0) {
      sections.push("", ...anomalies);
    }
    sections.push("", `UA: ${navigator.userAgent}`, `Time: ${new Date().toISOString()}`);
    const payload = sections.join("\n");
    void navigator.clipboard?.writeText(payload).then(() => {
      btnCopy.textContent = "OK";
      if (copyResetTimer !== undefined) {
        window.clearTimeout(copyResetTimer);
      }
      copyResetTimer = window.setTimeout(() => {
        btnCopy.textContent = "Copy";
      }, 1000);
    });
  });

  render();
  window.setInterval(render, RENDER_INTERVAL_MS);

  return {
    onFrame(deltaMs: number): void {
      if (deltaMs > frameMaxMs) {
        frameMaxMs = deltaMs;
      }
      if (deltaMs > CLIENT_FRAME_WARN_MS) {
        recordAnomaly("CLIENT", `frame=${Math.round(deltaMs)}ms`, performance.now());
      }
    },

    onPacketIn(bytesLen: number, _changed: boolean, bufferedAmount: number, nowMs: number): void {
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
        prevTick = d.server_tick;
        prevSnapMs = nowMs;

        if (snapGapMs > NET_GAP_WARN_MS || skipped > 0) {
          recordAnomaly("NET", `gap=${Math.round(snapGapMs)}ms skip=${skipped}`, nowMs);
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
        d.tick_max_ms > SERVER_TICK_WARN_MS ||
        (d.server_tps > 0 && d.server_tps < SERVER_TPS_WARN)
      ) {
        recordAnomaly(
          "SERVER",
          `tick=${d.tick_max_ms.toFixed(1)}ms tps=${d.server_tps.toFixed(1)}`,
          nowMs,
        );
      }
    },

    onOutgoingCmd(bufferedAmount: number, nowMs: number): void {
      cmdSendTimes.push(nowMs);
      if (cmdSendTimes.length > MAX_CMD_TIMES) {
        cmdSendTimes.shift();
      }
      lastBufferedAmount = bufferedAmount;
    },

    onDisconnect(): void {
      prevTick = 0;
      prevSnapMs = 0;
      prevAckSeq = 0;
      cmdSendTimes.length = 0;
    },
  };
}

function makeHeaderButton(label: string): HTMLButtonElement {
  const btn = document.createElement("button");
  btn.type = "button";
  btn.textContent = label;
  Object.assign(btn.style, {
    pointerEvents: "auto",
    cursor: "pointer",
    font: "10px/1.2 monospace",
    padding: "1px 5px",
    border: "1px solid rgba(219, 231, 255, 0.35)",
    borderRadius: "4px",
    background: "rgba(255, 255, 255, 0.08)",
    color: "#dbe7ff",
  });
  return btn;
}

function formatTimeHHMMSS(date: Date): string {
  const hh = String(date.getHours()).padStart(2, "0");
  const mm = String(date.getMinutes()).padStart(2, "0");
  const ss = String(date.getSeconds()).padStart(2, "0");
  return `${hh}:${mm}:${ss}`;
}
