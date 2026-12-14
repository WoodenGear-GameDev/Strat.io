/**
 * Верхняя левая полоса статов, кнопка быстрого апа Ядра и складная панель `DBG`.
 * Опирается на docs/client_and_controls.md §2 и docs/roadmap.md (Этап B.1).
 */
import type { UiState } from "../renderer/types";
import type { HudActions } from "./bridge";
import { formatCost, setText } from "./index";

/** Подключает верхнюю полосу ресурсов, кнопку апа Ядра и панель `DBG`. */
export function mountStatsHud(actions: HudActions): (state: UiState) => void {
  const energyRowEl = document.getElementById("energy-row") as HTMLDivElement;
  const energyEl = document.getElementById("hud-energy") as HTMLElement;
  const incomeEl = document.getElementById("hud-income") as HTMLSpanElement;
  const overcapEl = document.getElementById("hud-overcap") as HTMLSpanElement;
  const essenceEl = document.getElementById("hud-essence") as HTMLElement;
  const scoreEl = document.getElementById("hud-score") as HTMLElement;
  const supplyEl = document.getElementById("hud-supply") as HTMLElement;
  const btnUpgradeHq = document.getElementById("btn-upgrade-hq") as HTMLButtonElement;
  const hqLabelEl = document.getElementById("hud-hq-label") as HTMLSpanElement;

  const btnDbgToggle = document.getElementById("btn-dbg-toggle") as HTMLButtonElement;
  const dbgPanel = document.getElementById("hud-dbg") as HTMLDivElement;
  const dbgFps = document.getElementById("dbg-fps") as HTMLElement;
  const dbgTps = document.getElementById("dbg-tps") as HTMLElement;
  const dbgPing = document.getElementById("dbg-ping") as HTMLElement;
  const dbgTick = document.getElementById("dbg-tick") as HTMLElement;
  const dbgEntities = document.getElementById("dbg-entities") as HTMLElement;

  let dbgOpen = false;
  btnDbgToggle.addEventListener("click", () => {
    dbgOpen = !dbgOpen;
    dbgPanel.classList.toggle("hidden", !dbgOpen);
    btnDbgToggle.classList.toggle("active", dbgOpen);
    btnDbgToggle.setAttribute("aria-pressed", String(dbgOpen));
  });
  btnUpgradeHq.addEventListener("click", actions.onUpgradeHq);

  return (s: UiState): void => {
    const isOvercap = s.energy_cap > 0 && s.energy >= s.energy_cap;
    energyRowEl.classList.toggle("is-overcap", isOvercap);
    overcapEl.classList.toggle("hidden", !isOvercap);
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

    if (dbgOpen) {
      setText(dbgFps, String(s.fps));
      setText(dbgTps, s.server_tps > 0 ? s.server_tps.toFixed(1) : "—");
      setText(dbgPing, s.rtt_ms >= 0 ? `${s.rtt_ms} мс` : "—");
      setText(dbgTick, String(s.server_tick));
      setText(dbgEntities, String(s.entities_count));
    }
  };
}
