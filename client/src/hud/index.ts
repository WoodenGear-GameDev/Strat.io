/**
 * Корневой оркестратор DOM-HUD поверх контракта `HudBridge` (`docs/client_and_controls.md` §2).
 * Объединяет модули B.1 (`stats`, `leaderboard`, `selection`, `tactical_bar`, `toolbar`) и системные оверлеи.
 */
import "../styles/hud.css";
import type { UiState } from "../renderer/types";
import type { HudActions, HudBridge } from "./bridge";
import { mountLeaderboard } from "./leaderboard";
import { mountSelection } from "./selection";
import { mountStatsHud } from "./stats";
import { mountTacticalBar } from "./tactical_bar";
import { mountToolbar } from "./toolbar";

const BLOCKED_LEAK_EVENTS = [
  "pointerdown",
  "pointermove",
  "pointerup",
  "pointercancel",
  "wheel",
] as const;

/** Монтирует все модули HUD и возвращает `HudBridge` для периодического `sync(state)`. */
export function mountHudPanel(actions: HudActions): HudBridge {
  const hudRoot = document.getElementById("hud-root") as HTMLDivElement;
  const stopLeak = (event: Event): void => {
    event.stopPropagation();
  };
  for (const eventName of BLOCKED_LEAK_EVENTS) {
    hudRoot.addEventListener(eventName, stopLeak);
  }

  const vignetteEl = document.getElementById("damage-vignette") as HTMLDivElement;
  const toastEl = document.getElementById("toast") as HTMLDivElement;
  const confirmBar = document.getElementById("confirm-bar") as HTMLDivElement;
  const confirmText = document.getElementById("confirm-text") as HTMLSpanElement;
  const btnConfirmTp = document.getElementById("btn-confirm-tp") as HTMLButtonElement;
  const btnCancelTp = document.getElementById("btn-cancel-tp") as HTMLButtonElement;
  const gameOverOverlay = document.getElementById("gameover-overlay") as HTMLDivElement;
  const gameOverStats = document.getElementById("gameover-stats") as HTMLDivElement;
  const btnRespawn = document.getElementById("btn-respawn") as HTMLButtonElement;

  btnConfirmTp.addEventListener("click", actions.onConfirmTeleport);
  btnCancelTp.addEventListener("click", actions.onCancelTeleport);
  btnRespawn.addEventListener("click", actions.onRespawn);

  const syncStats = mountStatsHud(actions);
  const syncLeaderboard = mountLeaderboard();
  const syncSelection = mountSelection(actions);
  const syncTacticalBar = mountTacticalBar(actions);
  const syncToolbar = mountToolbar(actions);

  return {
    sync(s: UiState): void {
      vignetteEl.classList.toggle("active", s.under_attack);

      toastEl.hidden = !s.toast_text;
      if (s.toast_text) {
        setText(toastEl, s.toast_text);
      }

      const hasConfirm = s.teleport_confirm_cost !== null && s.teleport_confirm_cost !== undefined;
      confirmBar.hidden = !hasConfirm;
      if (hasConfirm) {
        setText(confirmText, `Прыжок: ${Math.round(s.teleport_confirm_cost!)} Эн.`);
      }

      syncStats(s);
      syncLeaderboard(s);
      syncSelection(s);
      syncTacticalBar(s);
      syncToolbar(s);

      gameOverOverlay.hidden = !s.game_over_text;
      if (s.game_over_text) {
        setText(gameOverStats, s.game_over_text);
      }
    },
  };
}

/** Обновляет `textContent` только при фактическом изменении строки (`prev !== next`). */
export function setText(el: HTMLElement, text: string): void {
  if (el.textContent !== text) {
    el.textContent = text;
  }
}

/** Компактно форматирует стоимость в Энергии/Эссенции для кнопок HUD. */
export function formatCost(energy: number, essence: number): string {
  const e = Math.round(energy);
  const s = Math.round(essence);
  if (s > 0 && e > 0) {
    return `${e}Э/${s}С`;
  }
  return s > 0 ? `${s}С` : `${e}Э`;
}
