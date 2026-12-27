/**
 * Локальный транспорт оффлайн-режима Stratio поверх `LocalMatch` (`stratio-wasm` + `stratio-room`).
 * Реализует тот же контракт `GameSocketHandle`, что и `ws.ts`, крутит тик `20` Гц локально,
 * замораживает мир при сворачивании/выходе и сохраняет его в IndexedDB.
 */
import { clearLocalWorld, loadLocalWorld, saveLocalWorld } from "../storage/local_world";
import type { GameSocketHandle, SocketCallbacks } from "./ws";
import { LocalMatch, type ClientApp } from "../wasm-pkg/stratio_wasm";

const LOCAL_TICK_MS = 50;
const AUTOSAVE_INTERVAL_MS = 20_000;

/** Параметры запуска локального мира. */
export interface LocalMatchConfig {
  nickname: string;
  /** Если `true` — сбрасывает сохранённый мир и создаёт новый со случайным сидом. */
  freshWorld?: boolean;
}

/** Расширенный хендл локальной комнаты с мгновенным респавном в тот же мир. */
export interface LocalMatchHandle extends GameSocketHandle {
  respawn: () => void;
}

/** Поднимает (или размораживает из IndexedDB) локальную комнату и связывает её с `ClientApp`. */
export async function connectLocalMatch(
  engine: ClientApp,
  callbacks: SocketCallbacks,
  config: LocalMatchConfig,
): Promise<LocalMatchHandle> {
  const nickname = config.nickname.trim() || "Player";
  let local: LocalMatch | null = null;

  if (config.freshWorld) {
    await clearLocalWorld();
  } else {
    const saved = await loadLocalWorld();
    if (saved && saved.byteLength > 0) {
      local = LocalMatch.from_save(saved, nickname) ?? null;
    }
  }
  if (!local) {
    const [seedLo, seedHi] = randomSeedPair();
    local = LocalMatch.new_world(seedLo, seedHi, nickname);
  }

  let closed = false;
  let ready = false;
  let wasGameOver = false;
  let tickTimer: number | null = null;
  let saveTimer: number | null = null;

  const persistNow = (): void => {
    if (closed || !local) return;
    const bytes = local.save_bytes();
    if (bytes.byteLength > 0) {
      void saveLocalWorld(bytes);
    }
  };

  const drainServerPackets = (): void => {
    if (closed || !local) return;
    for (let pkt = local.take_server_packet(); pkt !== undefined; pkt = local.take_server_packet()) {
      const changed = engine.on_server_packet(pkt, performance.now() >>> 0);
      callbacks.onDebugPacket?.(pkt.byteLength, changed, 0, performance.now());
      if (changed && !ready) {
        ready = true;
        callbacks.onReady();
      }
    }
  };

  const flushOutgoing = (): void => {
    if (closed || !local) return;
    for (let pkt = engine.take_outgoing(); pkt !== undefined; pkt = engine.take_outgoing()) {
      local.on_client_packet(pkt);
      if (ready) {
        callbacks.onDebugOutgoing?.(0, performance.now());
      }
    }
    drainServerPackets();
  };

  const stepLocalTick = (): void => {
    if (closed || !local) return;
    flushOutgoing();
    local.step_tick();
    drainServerPackets();

    const isGameOver = engine.ui_state().game_over;
    if (isGameOver && !wasGameOver) {
      wasGameOver = true;
      persistNow();
    } else if (!isGameOver) {
      wasGameOver = false;
    }
  };

  const startLoops = (): void => {
    if (closed || tickTimer !== null) return;
    tickTimer = window.setInterval(stepLocalTick, LOCAL_TICK_MS);
    saveTimer = window.setInterval(persistNow, AUTOSAVE_INTERVAL_MS);
  };

  const pauseLoops = (): void => {
    if (tickTimer !== null) {
      window.clearInterval(tickTimer);
      tickTimer = null;
    }
    if (saveTimer !== null) {
      window.clearInterval(saveTimer);
      saveTimer = null;
    }
  };

  const onVisibilityChange = (): void => {
    if (closed) return;
    if (document.visibilityState === "hidden") {
      // При сворачивании PWA замораживаем локальный мир и сразу сохраняем его на диск.
      pauseLoops();
      persistNow();
    } else {
      startLoops();
    }
  };

  const onPageHide = (): void => {
    pauseLoops();
    persistNow();
  };

  document.addEventListener("visibilitychange", onVisibilityChange);
  window.addEventListener("pagehide", onPageHide);

  engine.enable_online(nickname, nickname);
  flushOutgoing();
  callbacks.onStatus(null);
  callbacks.onTitle(`Stratio | ${nickname} (Локально)`);
  drainServerPackets();
  persistNow();
  startLoops();

  return {
    flushOutgoing,
    respawn: () => {
      if (closed || !local) return;
      if (!local.respawn(nickname)) return;
      wasGameOver = false;
      ready = false;
      engine.enable_online(nickname, nickname);
      flushOutgoing();
      drainServerPackets();
      persistNow();
    },
    close: () => {
      if (closed) return;
      pauseLoops();
      persistNow();
      closed = true;
      document.removeEventListener("visibilitychange", onVisibilityChange);
      window.removeEventListener("pagehide", onPageHide);
      local?.free();
      local = null;
      engine.on_disconnect();
      callbacks.onDisconnect(ready);
    },
  };
}

function randomSeedPair(): [number, number] {
  const buf = new Uint32Array(2);
  if (typeof crypto !== "undefined" && typeof crypto.getRandomValues === "function") {
    crypto.getRandomValues(buf);
  } else {
    buf[0] = (Date.now() >>> 0) ^ Math.floor(Math.random() * 0xffffffff);
    buf[1] = Math.floor(Math.random() * 0xffffffff) >>> 0;
  }
  return [buf[0] || 1, buf[1]];
}
