/**
 * Корневой оркестратор DOM-HUD поверх контракта `HudBridge`.
 * Опирается на docs/client_and_controls.md §2 и docs/roadmap.md (Этап B.1).
 */
import "../styles/hud.css";
import type { HudBridge } from "./bridge";
import { mountLeaderboard } from "./leaderboard";
import { mountSelection } from "./selection";
import { mountStatsHud } from "./stats";
import { mountTacticalBar } from "./tactical_bar";
import { mountToolbar } from "./toolbar";

/** События ввода, которые не должны протекать с интерактивного HUD на канвас/window. */
const BLOCKED_LEAK_EVENTS = [
  "pointerdown",
  "pointermove",
  "pointerup",
  "pointercancel",
  "wheel",
] as const;

/**
 * Монтирует корневой слой `.hud` внутрь `root` и подключает модули HUD к `bridge`.
 * Возвращает функцию полной очистки (отписки, снятие слушателей и удаление DOM).
 */
export function mountHud(root: HTMLElement, bridge: HudBridge): () => void {
  const hudRoot = document.createElement("div");
  hudRoot.className = "hud";
  root.appendChild(hudRoot);

  const stopLeak = (event: Event): void => {
    event.stopPropagation();
  };

  // Сам `.hud` имеет `pointer-events: none`, поэтому сюда всплывают события
  // только от интерактивных дочерних панелей и кнопок с `pointer-events: auto`.
  for (const eventName of BLOCKED_LEAK_EVENTS) {
    hudRoot.addEventListener(eventName, stopLeak);
  }

  const unmountStats = mountStatsHud(hudRoot, bridge);
  const unmountToolbar = mountToolbar(hudRoot, bridge);
  const unmountTacticalBar = mountTacticalBar(hudRoot, bridge);
  const unmountSelection = mountSelection(hudRoot, bridge);
  const unmountLeaderboard = mountLeaderboard(hudRoot, bridge);

  return () => {
    unmountLeaderboard();
    unmountSelection();
    unmountTacticalBar();
    unmountToolbar();
    unmountStats();
    for (const eventName of BLOCKED_LEAK_EVENTS) {
      hudRoot.removeEventListener(eventName, stopLeak);
    }
    hudRoot.remove();
  };
}
