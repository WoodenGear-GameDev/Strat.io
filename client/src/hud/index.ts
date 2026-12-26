/**
 * Корневой оркестратор DOM-HUD поверх контракта `HudBridge` (`docs/client_and_controls.md` §2).
 * Объединяет модули B.1 (`stats`, `leaderboard`, `tactical_bar`, `toolbar`) и системные оверлеи.
 */
import "../styles/hud.css";
import type { HudActions, HudBridge, UiState } from "./bridge";
import { mountLeaderboard } from "./leaderboard";
import { mountMobileDock } from "./mobile_dock";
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
  const unlockHintEl = document.getElementById("unlock-hint") as HTMLDivElement;
  const confirmBar = document.getElementById("confirm-bar") as HTMLDivElement;
  const confirmText = document.getElementById("confirm-text") as HTMLSpanElement;
  const btnConfirmTp = document.getElementById("btn-confirm-tp") as HTMLButtonElement;
  const btnCancelTp = document.getElementById("btn-cancel-tp") as HTMLButtonElement;
  const gameOverOverlay = document.getElementById("gameover-overlay") as HTMLDivElement;
  const goScoreEl = document.getElementById("go-stat-score") as HTMLDivElement;
  const goTimeEl = document.getElementById("go-stat-time") as HTMLDivElement;
  const goKillsEl = document.getElementById("go-stat-kills") as HTMLDivElement;
  const goGuestCta = document.getElementById("gameover-guest-cta") as HTMLDivElement;
  const btnGoLobby = document.getElementById("btn-go-lobby") as HTMLButtonElement;
  const btnGoRegister = document.getElementById("btn-gameover-register") as HTMLButtonElement;
  const btnRespawn = document.getElementById("btn-respawn") as HTMLButtonElement;

  const disarmConfirmTp = bindSafeConfirmClick(btnConfirmTp, actions.onConfirmTeleport);
  const disarmCancelTp = bindSafeConfirmClick(btnCancelTp, actions.onCancelTeleport);
  btnRespawn.addEventListener("click", actions.onRespawn);
  btnGoLobby.addEventListener("click", () => actions.onGoLobby?.());
  btnGoRegister.addEventListener("click", () => actions.onRegisterFromGameOver?.());

  const syncStats = mountStatsHud(actions);
  const syncLeaderboard = mountLeaderboard();
  const syncTacticalBar = mountTacticalBar(actions);
  const syncToolbar = mountToolbar(actions);
  const syncMobileDock = mountMobileDock(actions);
  let unlockHintHideTimer: number | null = null;
  let lastUnlockHintText = "";

  return {
    sync(s: UiState): void {
      vignetteEl.classList.toggle("active", s.under_attack);

      toastEl.hidden = !s.toast_text;
      if (s.toast_text) {
        setText(toastEl, s.toast_text);
      }

      if (s.unlock_hint_text) {
        if (unlockHintHideTimer !== null) {
          window.clearTimeout(unlockHintHideTimer);
          unlockHintHideTimer = null;
        }
        unlockHintEl.classList.remove("is-hiding");
        unlockHintEl.classList.toggle("tone-warp", Boolean(s.unlock_hint_warp));
        unlockHintEl.hidden = false;
        setText(unlockHintEl, s.unlock_hint_text);
        lastUnlockHintText = s.unlock_hint_text;
      } else if (!unlockHintEl.hidden && !unlockHintEl.classList.contains("is-hiding")) {
        if (lastUnlockHintText) {
          setText(unlockHintEl, lastUnlockHintText);
        }
        unlockHintEl.classList.add("is-hiding");
        unlockHintHideTimer = window.setTimeout(() => {
          unlockHintEl.hidden = true;
          unlockHintEl.classList.remove("is-hiding");
          unlockHintHideTimer = null;
        }, 260);
      }

      const hasConfirm = s.teleport_confirm_cost !== null && s.teleport_confirm_cost !== undefined;
      const wasHidden = confirmBar.hidden;
      confirmBar.hidden = !hasConfirm;
      if (!hasConfirm || wasHidden) {
        disarmConfirmTp();
        disarmCancelTp();
      }
      if (hasConfirm) {
        setText(confirmText, `Прыжок: ${Math.round(s.teleport_confirm_cost!)} Эн.`);
      }

      syncStats(s);
      syncLeaderboard(s);
      syncTacticalBar(s);
      syncToolbar(s);
      syncMobileDock(s);

      gameOverOverlay.hidden = !s.game_over;
      if (s.game_over) {
        const go = s.game_over;
        setText(goScoreEl, go.score.toLocaleString("ru-RU"));
        const sec = Math.max(0, go.survival_sec);
        setText(goTimeEl, `${Math.floor(sec / 60)}:${(sec % 60).toString().padStart(2, "0")}`);
        setText(goKillsEl, String(go.kills));
        goGuestCta.hidden = !(actions.isGuest?.() ?? false);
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

/** Игнорирует синтетический `click` (ghost-click) по кнопке без предшествующего `pointerdown` на ней. */
function bindSafeConfirmClick(btn: HTMLButtonElement, onClick: () => void): () => void {
  let armed = false;
  btn.addEventListener("pointerdown", () => {
    armed = true;
  });
  btn.addEventListener("pointercancel", () => {
    armed = false;
  });
  btn.addEventListener("pointerleave", () => {
    armed = false;
  });
  btn.addEventListener("click", (event) => {
    if (!armed && event.detail !== 0) {
      return;
    }
    armed = false;
    onClick();
  });
  return () => {
    armed = false;
  };
}
