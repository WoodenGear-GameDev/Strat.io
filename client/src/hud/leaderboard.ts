/**
 * Правый верхний виджет лидерборда текущего матча (топ-5 игроков).
 * Опирается на docs/client_and_controls.md §2 и docs/roadmap.md (Этап B.1).
 */
import type { HudBridge, HudLeaderboardEntry } from "./bridge";

const SVG_NS = "http://www.w3.org/2000/svg";
const MAX_LEADERBOARD_ROWS = 5;

/**
 * Монтирует панель `.hud-top-right` -> `.panel.lb-panel` в `.hud` и подписывается на `HudBridge`.
 * Возвращает функцию очистки (отписка, снятие слушателей и удаление DOM).
 */
export function mountLeaderboard(hudRoot: HTMLElement, bridge: HudBridge): () => void {
  const wrapper = el("div", "hud-top-right");
  const panel = el("div", "panel lb-panel");
  const header = el("div", "panel-header");

  const title = el("span", "panel-title");
  title.append(
    svgIcon("icon-sm trophy-tint", [
      ["M7 4h10v5a5 5 0 0 1-10 0V4z", "round"],
      ["M7 6H4v2a3 3 0 0 0 3 3M17 6h3v2a3 3 0 0 1-3 3M12 14v5M8 19h8", "round"],
    ], "2"),
    el("span", undefined, "Топ матча"),
  );

  const toggleBtn = el("button", "lb-collapse-btn");
  toggleBtn.type = "button";
  toggleBtn.title = "Свернуть / развернуть топ";
  toggleBtn.setAttribute("aria-expanded", "true");
  toggleBtn.appendChild(svgIcon("lb-chevron", [["M6 15l6-6 6 6", "round"]], "2.2"));

  const list = el("ol", "lb-list");
  header.append(title, toggleBtn);
  panel.append(header, list);
  wrapper.appendChild(panel);
  hudRoot.appendChild(wrapper);

  let prevKey: string | null = null;

  const stopPointerLeak = (event: Event): void => {
    event.stopPropagation();
  };

  const handleToggle = (): void => {
    const collapsed = panel.classList.toggle("collapsed");
    toggleBtn.setAttribute("aria-expanded", String(!collapsed));
  };

  panel.addEventListener("pointerdown", stopPointerLeak);
  toggleBtn.addEventListener("click", handleToggle);

  const unsubscribe = bridge.subscribe((state) => {
    const top = state.leaderboard.slice(0, MAX_LEADERBOARD_ROWS);
    const key = top.map((e) => `${e.id}:${e.name}:${e.score}:${e.isSelf ? 1 : 0}`).join("|");
    if (prevKey === key) {
      return;
    }
    prevKey = key;
    renderRows(list, top);
  });

  return () => {
    unsubscribe();
    panel.removeEventListener("pointerdown", stopPointerLeak);
    toggleBtn.removeEventListener("click", handleToggle);
    wrapper.remove();
  };
}

/** Перерисовывает строки топ-5 без использования `innerHTML`. */
function renderRows(list: HTMLOListElement, entries: readonly HudLeaderboardEntry[]): void {
  const rows = entries.map((entry, idx) => {
    const item = el("li", entry.isSelf ? "lb-item is-self" : "lb-item");
    const left = el("span", "lb-left");
    left.append(el("span", "lb-rank", String(idx + 1)), el("span", "lb-name", entry.name));
    item.append(left, el("span", "lb-score", String(entry.score)));
    return item;
  });
  list.replaceChildren(...rows);
}

/** Короткий хелпер создания HTML-элемента с опциональными классом и текстом. */
function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  className?: string,
  text?: string,
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (className !== undefined) {
    node.className = className;
  }
  if (text !== undefined) {
    node.textContent = text;
  }
  return node;
}

/** Создаёт компактную векторную иконку `24x24` через `SVG_NS`. */
function svgIcon(
  className: string,
  paths: readonly (readonly [string, "round" | "miter"])[],
  strokeWidth: string,
): SVGSVGElement {
  const svg = document.createElementNS(SVG_NS, "svg");
  svg.setAttribute("class", className);
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("aria-hidden", "true");
  for (const [d, linejoin] of paths) {
    const path = document.createElementNS(SVG_NS, "path");
    path.setAttribute("d", d);
    path.setAttribute("fill", "none");
    path.setAttribute("stroke", "currentColor");
    path.setAttribute("stroke-width", strokeWidth);
    path.setAttribute("stroke-linecap", "round");
    path.setAttribute("stroke-linejoin", linejoin);
    svg.appendChild(path);
  }
  return svg;
}
