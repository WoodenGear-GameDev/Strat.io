/**
 * Верхняя полоса статов и кнопка быстрого апа Ядра.
 * Опирается на docs/client_and_controls.md §2 и docs/roadmap.md (Этап B.1).
 */
import type { HudActions, UiState } from "./bridge";
import { formatCost, setText } from "./index";

/** Подключает верхнюю полосу ресурсов и кнопку апа Ядра. */
export function mountStatsHud(actions: HudActions): (state: UiState) => void {
  const energyEl = document.getElementById("hud-energy") as HTMLElement;
  const incomeEl = document.getElementById("hud-income") as HTMLSpanElement;
  const essenceEl = document.getElementById("hud-essence") as HTMLElement;
  const scoreEl = document.getElementById("hud-score") as HTMLElement;
  const supplyEl = document.getElementById("hud-supply") as HTMLElement;
  const btnUpgradeHq = document.getElementById("btn-upgrade-hq") as HTMLButtonElement;
  const hqLabelEl = document.getElementById("hud-hq-label") as HTMLSpanElement;

  btnUpgradeHq.addEventListener("click", actions.onUpgradeHq);

  return (s: UiState): void => {
    setText(energyEl, `${Math.floor(s.energy)} / ${Math.floor(s.energy_cap)}`);
    setText(incomeEl, `+${s.energy_rate.toFixed(1)}/с`);
    setText(essenceEl, String(Math.floor(s.essence)));
    setText(scoreEl, String(s.score));
    setText(supplyEl, `${s.supply_used} / ${s.supply_cap}`);

    btnUpgradeHq.disabled = !s.hq_can_upgrade;
    btnUpgradeHq.classList.toggle("hq-ready", s.hq_can_upgrade);
    setText(
      hqLabelEl,
      s.hq_has_upgrade
        ? `Ядро ${s.hq_level} → ${s.hq_level + 1} (${formatCost(s.hq_upgrade_energy, s.hq_upgrade_essence)})`
        : `Ядро ${s.hq_level} (MAX)`,
    );
  };
}
