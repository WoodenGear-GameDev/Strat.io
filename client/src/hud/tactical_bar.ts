/**
 * Единая для ПК и мобильных полоса тактических команд (`База ⇄ Дроны`, `Автоподкреп`, `Домой`).
 * Опирается на docs/client_and_controls.md §2–§3 и docs/roadmap.md (Этап B.1).
 */
import type { HudActions, UiState } from "./bridge";
import { setText } from "./index";

/** Подключает единую тактическую панель для ПК и мобильных экранов. */
export function mountTacticalBar(actions: HudActions): (state: UiState) => void {
  const btnCtx = document.getElementById("btn-ctx") as HTMLButtonElement;
  const btnAuto = document.getElementById("btn-auto") as HTMLButtonElement;
  const btnHome = document.getElementById("btn-home") as HTMLButtonElement;

  let lastState: UiState | null = null;

  btnCtx.addEventListener("click", () => {
    if (lastState?.context_is_drones) {
      actions.onBase();
    } else {
      actions.onDrones();
    }
  });
  btnAuto.addEventListener("click", actions.onToggleAutoReinforce);
  btnHome.addEventListener("click", actions.onRecallHome);

  return (s: UiState): void => {
    lastState = s;

    const ctxText = s.context_is_drones
      ? s.squad_count > 0
        ? `Дроны · ${s.squad_count}`
        : "Дроны"
      : "База";
    setText(btnCtx, ctxText);
    btnCtx.classList.toggle("is-drones", s.context_is_drones);
    btnCtx.disabled = !s.context_is_drones && !s.drones_enabled;

    btnAuto.disabled = !s.drones_enabled;
    btnAuto.classList.toggle("active", s.drones_enabled && s.auto_reinforce);
    btnHome.disabled = !s.recall_enabled;
  };
}
