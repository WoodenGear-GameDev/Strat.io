/**
 * Нижняя панель инструментов (5 модулей стройки, 3 действия и гиперпрыжок).
 * Опирается на docs/client_and_controls.md §2 и docs/roadmap.md (Этап B.1).
 */
import type { HudActions, UiState } from "./bridge";
import { formatCost, setText } from "./index";

/** Подключает нижнюю панель инструментов и кнопку Гиперпрыжка. */
export function mountToolbar(actions: HudActions): (state: UiState) => void {
  const btnTp = document.getElementById("btn-tp") as HTMLButtonElement;
  const tpLabel = document.getElementById("tp-label") as HTMLSpanElement;
  const toolItems = Array.from(document.querySelectorAll<HTMLButtonElement>("[data-tool]")).map(
    (btn) => ({
      btn,
      code: Number(btn.dataset.tool),
      costEl: btn.querySelector<HTMLElement>("[data-tool-cost]"),
    }),
  );

  btnTp.addEventListener("click", actions.onTeleportAim);
  for (const item of toolItems) {
    item.btn.addEventListener("click", () => actions.onSelectTool(item.code));
  }

  return (s: UiState): void => {
    btnTp.classList.toggle("active", s.teleport_aim);
    setText(
      tpLabel,
      s.teleport_aim && s.teleport_cost > 0 ? `${Math.round(s.teleport_cost)} Эн.` : "Гиперпрыжок",
    );

    for (const item of toolItems) {
      item.btn.classList.toggle("active", s.active_tool_code === item.code);
      if (item.code >= 0 && item.code < s.build_costs.length) {
        const cost = s.build_costs[item.code];
        item.btn.classList.toggle("unaffordable", !cost.can_afford);
        if (item.costEl) {
          setText(
            item.costEl,
            cost.unlocked
              ? formatCost(cost.energy, cost.essence)
              : `Ядро ${cost.required_hq_level}`,
          );
        }
      }
    }
  };
}
