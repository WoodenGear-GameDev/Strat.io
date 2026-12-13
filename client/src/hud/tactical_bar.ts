/**
 * Нижняя полоса из 4 тактических кнопок (`База`, `Дроны`, `Автоподкреп`, `Домой`).
 * Опирается на docs/client_and_controls.md §2–§3 и docs/roadmap.md (Этап B.1).
 */
import type { HudBridge, HudTacticalState, TacticalButtonId } from "./bridge";

/** Описание одной кнопки тактической полосы. */
interface TacticalButtonSpec {
  readonly id: TacticalButtonId;
  readonly label: string;
  readonly title: string;
  readonly className: string;
}

/** Фиксированный набор из 4 тактических кнопок над нижней панелью инструментов. */
const TACTICAL_ITEMS: readonly TacticalButtonSpec[] = [
  {
    id: "base",
    label: "База",
    title: "Переключиться на Базу [~ / Q / Tab]",
    className: "squad-pill",
  },
  {
    id: "drones",
    label: "Дроны",
    title: "Переключиться на Дронов [E / Tab]",
    className: "squad-pill combat",
  },
  {
    id: "auto_reinforce",
    label: "Автоподкреп",
    title: "Новые дроны из казарм автоматически летят в отряд [F]",
    className: "squad-pill combat",
  },
  {
    id: "recall_home",
    label: "Домой",
    title: "Вернуть дронов на базу в режим патруля [H]",
    className: "squad-pill",
  },
];

/**
 * Монтирует полосу из 4 тактических кнопок в `.hud` и связывает её с `HudBridge`.
 * Возвращает функцию очистки (отписка от моста, снятие слушателей и удаление DOM).
 */
export function mountTacticalBar(hudRoot: HTMLElement, bridge: HudBridge): () => void {
  const { barEl, buttons } = createTacticalBarDom();
  hudRoot.appendChild(barEl);

  let prev: HudTacticalState | null = null;

  const stopPointerLeak = (event: Event): void => {
    event.stopPropagation();
  };

  const handleBarClick = (event: Event): void => {
    const target = event.target;
    if (!(target instanceof Element)) {
      return;
    }
    const buttonEl = target.closest<HTMLButtonElement>("button[data-tactical]");
    if (buttonEl === null || buttonEl.disabled) {
      return;
    }
    const button = buttonEl.dataset.tactical as TacticalButtonId | undefined;
    if (button === undefined) {
      return;
    }
    bridge.dispatch({ type: "tactical", button });
  };

  barEl.addEventListener("pointerdown", stopPointerLeak);
  barEl.addEventListener("click", handleBarClick);

  const unsubscribe = bridge.subscribe((state) => {
    const next = state.toolbar.tactical;
    if (
      prev !== null &&
      prev.cameraContext === next.cameraContext &&
      prev.dronesDisabled === next.dronesDisabled &&
      prev.autoReinforce === next.autoReinforce &&
      prev.recallDisabled === next.recallDisabled
    ) {
      return;
    }
    prev = next;
    applyTacticalState(buttons, next);
  });

  return () => {
    unsubscribe();
    barEl.removeEventListener("pointerdown", stopPointerLeak);
    barEl.removeEventListener("click", handleBarClick);
    barEl.remove();
  };
}

/** Применяет состояние `HudTacticalState` к 4 кнопкам полосы. */
function applyTacticalState(
  buttons: Map<TacticalButtonId, HTMLButtonElement>,
  tactical: HudTacticalState,
): void {
  setButtonState(buttons.get("base"), tactical.cameraContext === "base", false);
  setButtonState(buttons.get("drones"), tactical.cameraContext === "drones", tactical.dronesDisabled);
  setButtonState(buttons.get("auto_reinforce"), tactical.autoReinforce, false);
  setButtonState(buttons.get("recall_home"), false, tactical.recallDisabled);
}

/** Обновляет `.active`, `aria-pressed` и `.disabled` у одной тактической кнопки. */
function setButtonState(
  button: HTMLButtonElement | undefined,
  active: boolean,
  disabled: boolean,
): void {
  if (button === undefined) {
    return;
  }
  button.classList.toggle("active", active);
  button.setAttribute("aria-pressed", String(active));
  button.disabled = disabled;
}

/** Собирает DOM тактической полосы 1 раз при монтировании. */
function createTacticalBarDom(): {
  barEl: HTMLElement;
  buttons: Map<TacticalButtonId, HTMLButtonElement>;
} {
  const barEl = document.createElement("div");
  barEl.className = "squad-bar";
  barEl.setAttribute("role", "group");
  barEl.setAttribute("aria-label", "Тактические команды");

  const buttons = new Map<TacticalButtonId, HTMLButtonElement>();
  for (const item of TACTICAL_ITEMS) {
    const button = document.createElement("button");
    button.type = "button";
    button.className = item.className;
    button.dataset.tactical = item.id;
    button.textContent = item.label;
    button.title = item.title;
    button.setAttribute("aria-pressed", "false");

    barEl.appendChild(button);
    buttons.set(item.id, button);
  }

  return { barEl, buttons };
}
