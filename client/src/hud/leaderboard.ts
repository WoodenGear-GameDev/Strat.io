/**
 * Правый верхний виджет лидерборда текущего матча.
 * Опирается на docs/client_and_controls.md §2 и docs/roadmap.md (Этап B.1).
 */
import type { UiState } from "./bridge";

/** Подключает складной виджет лидерборда матча. */
export function mountLeaderboard(): (state: UiState) => void {
  const lbWrap = document.getElementById("hud-lb-wrap") as HTMLDivElement;
  const lbPanel = document.getElementById("hud-lb-panel") as HTMLDivElement;
  const btnLbToggle = document.getElementById("btn-lb-toggle") as HTMLButtonElement;
  const lbHeader = lbPanel.querySelector(".panel-header") as HTMLDivElement;
  const leaderboardEl = document.getElementById("hud-leaderboard") as HTMLOListElement;

  let lbCollapsed = window.matchMedia("(max-width: 760px)").matches;
  let prevLeaderboardText = "";

  const applyCollapsed = (): void => {
    lbPanel.classList.toggle("collapsed", lbCollapsed);
    btnLbToggle.setAttribute("aria-expanded", String(!lbCollapsed));
  };
  applyCollapsed();

  lbHeader.addEventListener("click", () => {
    lbCollapsed = !lbCollapsed;
    applyCollapsed();
  });

  return (s: UiState): void => {
    const raw = s.leaderboard_text;
    const hasLb = raw.length > 0;
    lbWrap.classList.toggle("hidden", !hasLb);
    if (!hasLb || prevLeaderboardText === raw) {
      return;
    }
    prevLeaderboardText = raw;

    const rows = raw
      .split("\n")
      .map((line) => line.trim())
      .filter((line) => line.length > 0)
      .map((line) => {
        const li = document.createElement("li");
        li.className = "lb-item";
        li.textContent = line;
        return li;
      });
    leaderboardEl.replaceChildren(...rows);
  };
}
