/**
 * Точка входа браузерного клиента Stratio.
 * Подключается к `stratio-game`, монтирует PixiJS v8, миникарту и тактическую панель (120 мс).
 */
import { Application } from "pixi.js";
import { mountMinimap } from "./renderer/minimap";
import { mountStage } from "./renderer/stage";
import type { ArenaConfig, UiState } from "./renderer/types";
import { connectGameSocket } from "./transport/ws";
import initWasm, { ClientApp } from "./wasm-pkg/stratio_wasm";

const DRONE_KIND_LABELS = ["Рейдер", "Стрелок", "Титан"];

void bootstrap();

async function bootstrap(): Promise<void> {
  await initWasm();

  const app = new Application();
  await app.init({
    background: "#0b0f17",
    antialias: true,
    resolution: Math.min(window.devicePixelRatio || 1, 2),
    autoDensity: true,
    resizeTo: window,
  });

  document.body.appendChild(app.canvas);

  const connBanner = document.getElementById("conn-banner") as HTMLDivElement;
  const connText = document.getElementById("conn-text") as HTMLSpanElement;
  const btnReconnect = document.getElementById("btn-reconnect") as HTMLButtonElement;
  btnReconnect.addEventListener("click", () => window.location.reload());

  const engine = new ClientApp(app.screen.width, app.screen.height);
  const stage = mountStage(app, engine);
  const flushOutgoing = connectGameSocket(engine, stage, (status) => {
    connBanner.hidden = status === null;
    if (status !== null && connText.textContent !== status) {
      connText.textContent = status;
    }
  });
  stage.setOnOutgoing(flushOutgoing);

  const arena = engine.arena_config() as ArenaConfig;
  const minimapCanvas = document.getElementById("minimap") as HTMLCanvasElement;
  const minimap = mountMinimap(minimapCanvas, engine, arena);

  bindTacticalPanel(engine, minimap, flushOutgoing);
}

function bindTacticalPanel(
  engine: ClientApp,
  minimap: ReturnType<typeof mountMinimap>,
  flushOutgoing: () => void,
): void {
  const statusEl = document.getElementById("hud-status") as HTMLDivElement;
  const leaderboardEl = document.getElementById("hud-leaderboard") as HTMLDivElement;
  const vignetteEl = document.getElementById("damage-vignette") as HTMLDivElement;
  const gameOverOverlay = document.getElementById("gameover-overlay") as HTMLDivElement;
  const gameOverStats = document.getElementById("gameover-stats") as HTMLDivElement;
  const btnRespawn = document.getElementById("btn-respawn") as HTMLButtonElement;

  const barracksRow = document.getElementById("hud-barracks") as HTMLDivElement;
  const btnPause = document.getElementById("btn-barracks-pause") as HTMLButtonElement;
  const btnKind = document.getElementById("btn-barracks-kind") as HTMLButtonElement;

  const turretRow = document.getElementById("hud-turret") as HTMLDivElement;
  const turretBtns = [0, 1, 2].map(
    (i) => document.getElementById(`btn-turret-${i}`) as HTMLButtonElement,
  );

  const btnBase = document.getElementById("btn-base") as HTMLButtonElement;
  const btnDrones = document.getElementById("btn-drones") as HTMLButtonElement;
  const btnAuto = document.getElementById("btn-auto") as HTMLButtonElement;
  const btnHome = document.getElementById("btn-home") as HTMLButtonElement;
  const btnTp = document.getElementById("btn-tp") as HTMLButtonElement;
  const toolBtns = Array.from(document.querySelectorAll<HTMLButtonElement>("[data-tool]"));

  const setText = (el: HTMLElement, text: string): void => {
    if (el.textContent !== text) {
      el.textContent = text;
    }
  };

  const syncUi = (): void => {
    minimap.draw();
    const s = engine.ui_state() as UiState;

    leaderboardEl.hidden = s.leaderboard_text.length === 0;
    setText(leaderboardEl, s.leaderboard_text);

    gameOverOverlay.hidden = !s.game_over_text;
    if (s.game_over_text) {
      setText(gameOverStats, s.game_over_text);
    }

    const tpHint = s.teleport_aim ? ` | Прыжок: ${Math.round(s.teleport_cost)} Эн.` : "";
    setText(
      statusEl,
      `Очки: ${s.score} | Энергия: ${Math.floor(s.energy)} | Эссенция: ${Math.floor(s.essence)} | Отряд: ${s.squad_count} / Гарн.: ${s.garrison_count}${tpHint}`,
    );

    vignetteEl.classList.toggle("active", s.under_attack);
    btnBase.classList.toggle("active", !s.context_is_drones);
    btnDrones.classList.toggle("active", s.context_is_drones);
    btnDrones.disabled = !s.drones_enabled;
    btnAuto.classList.toggle("active", s.auto_reinforce);
    btnHome.disabled = !s.recall_enabled;
    btnTp.classList.toggle("active", s.teleport_aim);
    for (const btn of toolBtns) {
      btn.classList.toggle("active", s.active_tool_code === Number(btn.dataset.tool));
    }

    barracksRow.hidden = !s.has_selected_barracks;
    if (s.has_selected_barracks) {
      setText(btnPause, s.barracks_paused ? "Пуск" : "Пауза");
      setText(
        btnKind,
        `Дрон (Lv${s.barracks_level}): ${DRONE_KIND_LABELS[s.barracks_drone_kind] ?? "Рейдер"}`,
      );
    }

    turretRow.hidden = !s.has_selected_turret;
    if (s.has_selected_turret) {
      turretBtns[0].classList.toggle("active", s.turret_mode === 0);
      turretBtns[1].classList.toggle("active", s.turret_mode === 1);
      turretBtns[2].classList.toggle("active", s.turret_mode === 2);
      turretBtns[1].disabled = s.turret_level < 2;
      turretBtns[2].disabled = s.turret_level < 3;
    }
  };

  btnBase.addEventListener("click", () => {
    engine.btn_base();
    flushOutgoing();
    syncUi();
  });
  btnDrones.addEventListener("click", () => {
    engine.btn_drones();
    syncUi();
  });
  btnAuto.addEventListener("click", () => {
    engine.btn_toggle_auto_reinforce();
    flushOutgoing();
    syncUi();
  });
  btnHome.addEventListener("click", () => {
    engine.btn_recall_home();
    flushOutgoing();
    syncUi();
  });
  btnTp.addEventListener("click", () => {
    engine.btn_teleport_aim();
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
  for (let mode = 0; mode < turretBtns.length; mode += 1) {
    turretBtns[mode].addEventListener("click", () => {
      if (engine.set_selected_turret_mode(mode)) {
        flushOutgoing();
        syncUi();
      }
    });
  }
  for (const btn of toolBtns) {
    const code = Number(btn.dataset.tool);
    btn.addEventListener("click", () => {
      engine.select_tool_code(code);
      syncUi();
    });
  }
  btnRespawn.addEventListener("click", () => window.location.reload());

  syncUi();
  window.setInterval(syncUi, 120);
}
