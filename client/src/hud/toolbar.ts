/**
 * Нижняя панель инструментов (5 модулей стройки, 3 действия и гиперпрыжок).
 * Опирается на docs/client_and_controls.md §2 и docs/roadmap.md (Этап B.1).
 */
import type { HudBridge, HudToolId } from "./bridge";

/** Описание одной кнопки инструмента на нижней панели. */
interface ToolButtonSpec {
  readonly id: HudToolId;
  readonly hotkey: string;
  readonly label: string;
  readonly title: string;
  readonly className: string;
  readonly svgBody: string;
}

/** Фиксированный набор инструментов нижней панели в порядке 1-в-1 из прототипа. */
const TOOLBAR_ITEMS: readonly ToolButtonSpec[] = [
  {
    id: "generator",
    hotkey: "1",
    label: "Генератор",
    title: "Генератор [1]",
    className: "tool-btn build-btn",
    svgBody:
      '<circle cx="12" cy="12" r="8.5" fill="none" stroke="currentColor" stroke-width="2" />' +
      '<polygon points="12,6.5 16,12 12,17.5 8,12" fill="currentColor" />',
  },
  {
    id: "turret",
    hotkey: "2",
    label: "Турель",
    title: "Турель [2]",
    className: "tool-btn build-btn",
    svgBody:
      '<circle cx="10.5" cy="12" r="6.5" fill="none" stroke="currentColor" stroke-width="2.4" />' +
      '<path d="M15.5 9.5h6v5h-6" fill="currentColor" opacity="0.9" />' +
      '<circle cx="10.5" cy="12" r="2.2" fill="currentColor" />',
  },
  {
    id: "barracks",
    hotkey: "3",
    label: "Дроны",
    title: "Дроны [3]",
    className: "tool-btn build-btn",
    svgBody:
      '<polygon points="12,3.5 20.5,12 12,20.5 3.5,12" fill="none" stroke="currentColor" stroke-width="2" stroke-linejoin="round" />' +
      '<path d="M9.5 13.5L12 10.5l2.5 3" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" />',
  },
  {
    id: "node",
    hotkey: "4",
    label: "Узел",
    title: "Узел [4]",
    className: "tool-btn build-btn",
    svgBody:
      '<polygon points="12,3 19.8,7.5 19.8,16.5 12,21 4.2,16.5 4.2,7.5" fill="none" stroke="currentColor" stroke-width="2" stroke-linejoin="round" />' +
      '<polygon points="12,8 15.5,14 8.5,14" fill="currentColor" />',
  },
  {
    id: "engine",
    hotkey: "5",
    label: "Движок",
    title: "Движок [5]",
    className: "tool-btn build-btn",
    svgBody:
      '<circle cx="12" cy="12" r="7.5" fill="none" stroke="currentColor" stroke-width="2" />' +
      '<circle cx="12" cy="12" r="3" fill="currentColor" />' +
      '<path d="M12 2.5v2.5M12 19v2.5M2.5 12H5M19 12h2.5" stroke="currentColor" stroke-width="2" stroke-linecap="round" />',
  },
  {
    id: "upgrade",
    hotkey: "U",
    label: "Улучшить",
    title: "Улучшение по клику [U]",
    className: "tool-btn cmd-btn action-upgrade-btn",
    svgBody:
      '<path d="M12 19V5M6 11l6-6 6 6" fill="none" stroke="currentColor" stroke-width="2.3" stroke-linecap="round" stroke-linejoin="round" />',
  },
  {
    id: "repair",
    hotkey: "R",
    label: "Ремонт",
    title: "Ремонт по клику [R]",
    className: "tool-btn cmd-btn action-repair-btn",
    svgBody:
      '<path d="M15.7 5.8a4.2 4.2 0 0 0-5.4 5.4l-5.6 5.6a1.65 1.65 0 0 0 2.3 2.3l5.6-5.6a4.2 4.2 0 0 0 5.4-5.4l-2.3 2.3-2.3-2.3 2.3-2.3z" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round" />',
  },
  {
    id: "sell",
    hotkey: "X",
    label: "Снести",
    title: "Снос по клику [X]",
    className: "tool-btn cmd-btn action-sell-btn",
    svgBody:
      '<path d="M3 6h18M8 6V4h8v2M6 6l1 14h10l1-14" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" />',
  },
  {
    id: "teleport",
    hotkey: "T",
    label: "Гиперпрыжок",
    title: "Гиперпрыжок зоны [T]",
    className: "tool-btn cmd-btn warp-btn",
    svgBody:
      '<circle cx="12" cy="12" r="8" fill="none" stroke="currentColor" stroke-width="1.9" stroke-dasharray="10 4" />' +
      '<circle cx="12" cy="12" r="4" fill="none" stroke="currentColor" stroke-width="2" />' +
      '<circle cx="12" cy="12" r="1.4" fill="currentColor" />',
  },
];

/**
 * Монтирует нижнюю панель инструментов в `.hud` и синхронизирует `activeTool` с `HudBridge`.
 * Возвращает функцию очистки (отписка от моста, снятие слушателей и удаление DOM).
 */
export function mountToolbar(hudRoot: HTMLElement, bridge: HudBridge): () => void {
  const { containerEl, toolbarEl, buttons } = createToolbarDom();
  hudRoot.appendChild(containerEl);

  // undefined гарантирует первичную синхронизацию даже при activeTool === null.
  let prevActiveTool: HudToolId | null | undefined = undefined;

  const stopPointerLeak = (event: Event): void => {
    event.stopPropagation();
  };

  const handleToolbarClick = (event: Event): void => {
    const target = event.target;
    if (!(target instanceof Element)) {
      return;
    }
    const button = target.closest<HTMLButtonElement>("button[data-tool]");
    if (button === null) {
      return;
    }
    const tool = button.dataset.tool as HudToolId | undefined;
    if (tool === undefined) {
      return;
    }
    const nextTool = bridge.getState().toolbar.activeTool === tool ? null : tool;
    bridge.dispatch({ type: "select_tool", tool: nextTool });
  };

  toolbarEl.addEventListener("pointerdown", stopPointerLeak);
  toolbarEl.addEventListener("click", handleToolbarClick);

  const unsubscribe = bridge.subscribe((state) => {
    const nextTool = state.toolbar.activeTool;
    if (prevActiveTool === nextTool) {
      return;
    }
    prevActiveTool = nextTool;

    for (const [toolId, button] of buttons) {
      const isActive = toolId === nextTool;
      button.classList.toggle("active", isActive);
      button.setAttribute("aria-pressed", String(isActive));
    }
  });

  return () => {
    unsubscribe();
    toolbarEl.removeEventListener("pointerdown", stopPointerLeak);
    toolbarEl.removeEventListener("click", handleToolbarClick);
    containerEl.remove();
  };
}

/** Собирает DOM нижней панели инструментов 1 раз при монтировании. */
function createToolbarDom(): {
  containerEl: HTMLElement;
  toolbarEl: HTMLElement;
  buttons: Map<HudToolId, HTMLButtonElement>;
} {
  const containerEl = document.createElement("div");
  containerEl.className = "hud-bottom";

  const toolbarEl = document.createElement("div");
  toolbarEl.className = "panel toolbar";
  toolbarEl.setAttribute("role", "toolbar");
  toolbarEl.setAttribute("aria-label", "Панель управления");

  const buttons = new Map<HudToolId, HTMLButtonElement>();
  for (const item of TOOLBAR_ITEMS) {
    if (item.id === "teleport") {
      const sep = document.createElement("div");
      sep.className = "sep";
      sep.setAttribute("aria-hidden", "true");
      toolbarEl.appendChild(sep);
    }

    const button = document.createElement("button");
    button.type = "button";
    button.className = item.className;
    button.dataset.tool = item.id;
    button.title = item.title;
    button.setAttribute("aria-pressed", "false");
    button.innerHTML =
      `<span class="hotkey">${item.hotkey}</span>` +
      `<svg class="tool-svg" viewBox="0 0 24 24" aria-hidden="true">${item.svgBody}</svg>` +
      `<span class="tool-name">${item.label}</span>`;

    toolbarEl.appendChild(button);
    buttons.set(item.id, button);
  }

  containerEl.appendChild(toolbarEl);
  return { containerEl, toolbarEl, buttons };
}
