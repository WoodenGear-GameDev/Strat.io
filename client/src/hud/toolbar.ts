/**
 * Нижняя панель инструментов (5 модулей стройки, 3 действия и гиперпрыжок).
 * Опирается на docs/client_and_controls.md §2 и docs/roadmap.md (Этап B.1).
 */
import type { UiState } from "../renderer/types";
import type { HudActions } from "./bridge";
import { formatCost, setText } from "./index";

/** Подключает нижнюю панель инструментов и кнопку Гиперпрыжка. */
export function mountToolbar(actions: HudActions): (state: UiState) => void {
  const btnTp = document.getElementById("btn-tp") as HTMLButtonElement;
  const tpLabel = document.getElementById("tp-label") as HTMLSpanElement;
  const toolBtns = Array.from(document.querySelectorAll<HTMLButtonElement>("[data-tool]"));

  btnTp.addEventListener("click", actions.onTeleportAim);
  for (const btn of toolBtns) {
    const code = Number(btn.dataset.tool);
    btn.addEventListener("click", () => actions.onSelectTool(code));
  }

  return (s: UiState): void => {
    btnTp.classList.toggle("active", s.teleport_aim);
    setText(
      tpLabel,
      s.teleport_aim && s.teleport_cost > 0 ? `${Math.round(s.teleport_cost)} Эн.` : "Гиперпрыжок",
    );

    for (const btn of toolBtns) {
      const code = Number(btn.dataset.tool);
      btn.classList.toggle("active", s.active_tool_code === code);
      if (code >= 0 && code < s.build_costs.length) {
        const cost = s.build_costs[code];
        btn.classList.toggle("unaffordable", !cost.can_afford);
        const costEl = btn.querySelector<HTMLElement>("[data-tool-cost]");
        if (costEl) {
          setText(costEl, formatCost(cost.energy, cost.essence));
        }
      }
    }
  };
}
