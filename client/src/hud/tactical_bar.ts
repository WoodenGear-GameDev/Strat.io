/**
 * Нижняя полоса из 4 тактических кнопок (`База`, `Дроны`, `Автоподкреп`, `Домой`).
 * Опирается на docs/client_and_controls.md §2–§3 и docs/roadmap.md (Этап B.1).
 */
import type { HudActions, UiState } from "./bridge";
import { setText } from "./index";

/** Подключает 4 тактические кнопки над нижней панелью инструментов. */
export function mountTacticalBar(actions: HudActions): (state: UiState) => void {
  const btnBase = document.getElementById("btn-base") as HTMLButtonElement;
  const btnDrones = document.getElementById("btn-drones") as HTMLButtonElement;
  const btnAuto = document.getElementById("btn-auto") as HTMLButtonElement;
  const btnHome = document.getElementById("btn-home") as HTMLButtonElement;

  btnBase.addEventListener("click", actions.onBase);
  btnDrones.addEventListener("click", actions.onDrones);
  btnAuto.addEventListener("click", actions.onToggleAutoReinforce);
  btnHome.addEventListener("click", actions.onRecallHome);

  return (s: UiState): void => {
    btnBase.classList.toggle("active", !s.context_is_drones);
    btnDrones.classList.toggle("active", s.context_is_drones);
    btnDrones.disabled = !s.drones_enabled;
    setText(btnDrones, s.squad_count > 0 ? `Дроны · ${s.squad_count}` : "Дроны");
    btnAuto.disabled = !s.drones_enabled;
    btnAuto.classList.toggle("active", s.drones_enabled && s.auto_reinforce);
    btnHome.disabled = !s.recall_enabled;
  };
}
