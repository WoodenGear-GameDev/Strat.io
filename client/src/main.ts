/**
 * Точка входа браузерного клиента Stratio.
 * Опирается на docs/client_and_controls.md §1 (простой рендер PixiJS v8)
 * и docs/roadmap.md (Этап A.1 — базовое окно браузера).
 */
import { Application } from "pixi.js";
import { mountHud } from "./hud";
import { mountStage } from "./renderer/stage";
import { startMockTransport } from "./transport/mock";
import { connectDevSocket } from "./transport/ws";
import initWasm, { ClientApp } from "./wasm-pkg/stratio_wasm";

void bootstrap();

/** Инициализирует WASM-мост (или `?mock=1` без WASM/сервера) и запускает клиент. */
async function bootstrap(): Promise<void> {
  if (isMockMode()) {
    const mock = startMockTransport();
    mountHud(document.body, mock.bridge);
    return;
  }

  // Сначала загружаем бинарник .wasm — до этого вызывать конструкторы/функции Rust нельзя.
  await initWasm();

  const app = new Application();

  // В PixiJS v8 рендерер (WebGL/WebGPU) выбирается асинхронно через init():
  // - `resolution` поднимает внутренний буфер до HiDPI-экрана (кап 2x бережёт мобильный GPU);
  // - `autoDensity: true` оставляет логические координаты `app.screen` и `PointerEvent` в CSS-пикселях;
  // - `resizeTo: window` автоматически подстраивает размер канваса под окно.
  await app.init({
    background: "#0b0f17",
    antialias: true,
    resolution: Math.min(window.devicePixelRatio || 1, 2),
    autoDensity: true,
    resizeTo: window,
  });

  document.body.appendChild(app.canvas);

  // `ClientApp` живёт всё время работы вкладки: он 1 раз парсит `balance/world.toml`
  // и хранит состояние камеры `База` в памяти WASM.
  const engine = new ClientApp(app.screen.width, app.screen.height);
  const stage = mountStage(app, engine);
  const flushOutgoing = connectDevSocket(engine, stage);
  stage.setOnOutgoing(flushOutgoing);
  bindTacticalPanel(engine, stage, flushOutgoing);
}

const DRONE_KIND_LABELS = ["Рейдер", "Стрелок", "Титан"];

/**
 * Подключает 4 нижние тактические кнопки и мини-панель выделенной Казармы.
 * Обновляет текст/disabled с троттлингом 120 мс и проверкой `prev !== next` (AGENTS.md §6.3).
 */
function bindTacticalPanel(
  engine: ClientApp,
  stage: ReturnType<typeof mountStage>,
  flushOutgoing: () => void,
): void {
  const statusEl = document.getElementById("hud-status") as HTMLDivElement;
  const barracksRow = document.getElementById("hud-barracks") as HTMLDivElement;
  const btnPause = document.getElementById("btn-barracks-pause") as HTMLButtonElement;
  const btnKind = document.getElementById("btn-barracks-kind") as HTMLButtonElement;
  const btnBase = document.getElementById("btn-base") as HTMLButtonElement;
  const btnDrones = document.getElementById("btn-drones") as HTMLButtonElement;
  const btnAuto = document.getElementById("btn-auto") as HTMLButtonElement;
  const btnHome = document.getElementById("btn-home") as HTMLButtonElement;

  const syncUi = (): void => {
    const s = engine.ui_state();
    try {
      const statusText = `Энергия: ${Math.floor(s.energy)} | Эссенция: ${Math.floor(s.essence)} | Отряд: ${s.squad_count} / Гарн.: ${s.garrison_count}`;
      if (statusEl.textContent !== statusText) {
        statusEl.textContent = statusText;
      }

      btnBase.classList.toggle("active", !s.context_is_drones);
      btnDrones.classList.toggle("active", s.context_is_drones);
      btnDrones.disabled = !s.drones_enabled;
      btnAuto.classList.toggle("active", s.auto_reinforce);
      btnHome.disabled = !s.recall_enabled;

      barracksRow.hidden = !s.has_selected_barracks;
      if (s.has_selected_barracks) {
        const pauseLabel = s.barracks_paused ? "Пуск" : "Пауза";
        if (btnPause.textContent !== pauseLabel) {
          btnPause.textContent = pauseLabel;
        }
        const kindLabel = `Дрон (Lv${s.barracks_level}): ${DRONE_KIND_LABELS[s.barracks_drone_kind] ?? "Рейдер"}`;
        if (btnKind.textContent !== kindLabel) {
          btnKind.textContent = kindLabel;
        }
      }
    } finally {
      s.free();
    }
  };

  btnBase.addEventListener("click", () => {
    engine.btn_base();
    stage.applyCamera();
    flushOutgoing();
    syncUi();
  });
  btnDrones.addEventListener("click", () => {
    engine.btn_drones();
    stage.applyCamera();
    syncUi();
  });
  btnAuto.addEventListener("click", () => {
    engine.btn_toggle_auto_reinforce();
    flushOutgoing();
    syncUi();
  });
  btnHome.addEventListener("click", () => {
    engine.btn_recall_home();
    stage.applyCamera();
    flushOutgoing();
    syncUi();
  });
  btnPause.addEventListener("click", () => {
    if (engine.toggle_selected_barracks_pause()) {
      flushOutgoing();
      syncUi();
    }
  });
  btnKind.addEventListener("click", () => {
    if (engine.cycle_selected_barracks_drone()) {
      flushOutgoing();
      syncUi();
    }
  });

  syncUi();
  window.setInterval(syncUi, 120);
}

/** Проверяет наличие `?mock=1` в query-параметрах URL. */
function isMockMode(): boolean {
  return new URLSearchParams(window.location.search).get("mock") === "1";
}
