// Тонкая точка входа клиента: связывает WebAssembly-ядро (`ClientApp`),
// транспорт (`GameNet`), рендер (`ArenaRenderer`) и DOM-HUD.

import { Application } from "pixi.js";
import {
  createMockHudDriver,
  mountHud,
  mountMetaUi,
  setApiMockMode,
} from "./hud/index.js";
import { GameNet } from "./net";
import { ArenaRenderer } from "./render/renderer";
import initWasm, { ClientApp } from "./wasm/stratio_wasm.js";

// Период обновления DOM-HUD (мс), чтобы не перестраивать текст на каждом кадре.
const HUD_UPDATE_INTERVAL_MS = 250;

async function bootstrap(): Promise<void> {
  const isMock = new URLSearchParams(window.location.search).get("mock") === "1";

  const root = document.getElementById("app");
  if (!root) {
    throw new Error("Missing #app container");
  }

  // 1. Инициализируем PixiJS v8 асинхронно (нейтральный угольный фон --md-surface).
  const pixiApp = new Application();
  await pixiApp.init({
    resizeTo: window,
    background: 0x121316,
    antialias: true,
  });
  root.appendChild(pixiApp.canvas);

  // Автономный режим ?mock=1 для разработки лобби и HUD без WASM и WebSocket-сервера.
  if (isMock) {
    // Скрываем legacy-плашку #hud из index.html, чтобы она не отображалась в лобби
    // и не перекрывала верхний левый блок боевого HUD.
    document.getElementById("hud")?.classList.add("hud-hidden");
    setApiMockMode(true);

    let hud: ReturnType<typeof mountHud> | null = null;
    let mockDriver: ReturnType<typeof createMockHudDriver> | null = null;

    const returnToLobby = (): void => {
      mockDriver?.dispose();
      mockDriver = null;
      hud?.dispose();
      hud = null;
      metaUi.showLobby();
    };

    const enterBattle = (): void => {
      metaUi.hideLobby();
      hud = mountHud(root, {
        isMock: true,
        onReturnToLobby: returnToLobby,
        onHudAction: (actionCode, arg) => {
          mockDriver?.onHudAction(actionCode, arg);
        },
      });
      mockDriver = createMockHudDriver(
        root,
        (state) => {
          hud?.update(state);
        },
        returnToLobby,
      );
    };

    const metaUi = mountMetaUi(root, {
      isMock: true,
      onEnterBattle: () => {
        enterBattle();
      },
    });
    return;
  }

  const fpsEl = document.getElementById("hud-fps");
  const rttEl = document.getElementById("hud-rtt");
  if (!fpsEl || !rttEl) {
    throw new Error("Missing required DOM elements (#hud-fps, #hud-rtt)");
  }

  // 2. Загружаем WASM-модуль и сохраняем ссылку на `wasm.memory` для чтения буферов.
  const wasm = await initWasm();
  const clientApp = new ClientApp();

  // 3. Создаём рендер арены с радиусами из Rust (`BalanceConfig`), без хардкода в TS.
  const renderer = new ArenaRenderer(
    pixiApp,
    clientApp.arena_radius(),
    clientApp.ring1_radius(),
    clientApp.ring2_radius(),
    clientApp.dot_radius(),
  );

  // 4. Подключаем WebSocket-транспорт (`?lag=N` обрабатывается внутри `GameNet`).
  const net = new GameNet({
    onOpen: () => {
      clientApp.on_ws_open();
      flushOutgoing(clientApp, net);
    },
    onBytes: (bytes) => {
      clientApp.on_ws_bytes(bytes, performance.now());
    },
  });

  // 5. Пробрасываем события мыши и колёсика в WASM без логики на стороне TS.
  const canvas = pixiApp.canvas;
  canvas.addEventListener("contextmenu", (e) => {
    e.preventDefault();
  });
  canvas.addEventListener("pointerdown", (e) => {
    const rect = canvas.getBoundingClientRect();
    clientApp.on_pointer_down(e.clientX - rect.left, e.clientY - rect.top, e.button);
    flushOutgoing(clientApp, net);
  });
  window.addEventListener("pointermove", (e) => {
    const rect = canvas.getBoundingClientRect();
    clientApp.on_pointer_move(e.clientX - rect.left, e.clientY - rect.top);
  });
  window.addEventListener("pointerup", (e) => {
    clientApp.on_pointer_up(e.button);
  });
  canvas.addEventListener(
    "wheel",
    (e) => {
      e.preventDefault();
      const rect = canvas.getBoundingClientRect();
      clientApp.on_wheel(e.deltaY, e.clientX - rect.left, e.clientY - rect.top);
    },
    { passive: false },
  );

  // 6. Главный цикл кадра PixiJS (`requestAnimationFrame`):
  //    шаг WASM -> отправка пакетов -> чтение свежих Float32Array -> рендер -> HUD.
  let lastHudUpdateMs = 0;
  pixiApp.ticker.add(() => {
    const nowMs = performance.now();
    const width = pixiApp.screen.width;
    const height = pixiApp.screen.height;

    clientApp.tick_frame(nowMs, width, height);
    flushOutgoing(clientApp, net);

    // ВАЖНО (AGENTS.md): создаём Float32Array ВСЕГДА заново на каждом кадре,
    // потому что при росте памяти WASM (`memory.grow`) старый view становится невалидным.
    const cameraBuf = new Float32Array(
      wasm.memory.buffer,
      clientApp.camera_ptr(),
      clientApp.camera_len(),
    );
    const dotsBuf = new Float32Array(
      wasm.memory.buffer,
      clientApp.dots_ptr(),
      clientApp.dots_len(),
    );

    renderer.render(cameraBuf, dotsBuf, width, height);

    if (nowMs - lastHudUpdateMs >= HUD_UPDATE_INTERVAL_MS) {
      lastHudUpdateMs = nowMs;
      fpsEl.textContent = `FPS: ${Math.round(pixiApp.ticker.FPS)}`;
      rttEl.textContent = `RTT: ${Math.round(clientApp.rtt_ms())} ms`;
    }
  });
}

// Выгружает все накопленные в WASM бинарные пакеты в WebSocket.
function flushOutgoing(clientApp: ClientApp, net: GameNet): void {
  for (;;) {
    const packet = clientApp.take_outgoing_bytes();
    if (!packet) {
      break;
    }
    net.send(packet);
  }
}

void bootstrap();
