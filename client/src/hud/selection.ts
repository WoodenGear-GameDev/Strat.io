/**
 * Контекстная карточка выделенного здания (`.panel.building-card`).
 * Опирается на docs/client_and_controls.md §2 и docs/roadmap.md (Этап B.1).
 */
import type {
  DroneType,
  HudBridge,
  HudBuildingKind,
  HudSelectionState,
  TurretMode,
} from "./bridge";

/** Подписи типов зданий на русском языке. */
const BUILDING_NAMES: Record<HudBuildingKind, string> = {
  hq: "Ядро",
  generator: "Генератор",
  turret: "Турель",
  barracks: "Казарма",
  node: "Узел",
  engine: "Движок",
};

/** Боевые режимы Турели в порядке отображения кнопок. */
const TURRET_MODES: readonly { readonly mode: TurretMode; readonly label: string }[] = [
  { mode: "autocannon", label: "Автопушка" },
  { mode: "plasma", label: "Плазма" },
  { mode: "siege", label: "Осадная" },
];

/** Типы дронов Казармы в порядке отображения кнопок. */
const DRONE_TYPES: readonly { readonly droneType: DroneType; readonly label: string }[] = [
  { droneType: "raider", label: "Рейдер" },
  { droneType: "gunner", label: "Стрелок" },
  { droneType: "titan", label: "Титан" },
];

/** Кэш последних записанных в DOM значений, чтобы не трогать DOM впустую. */
interface SelectionDomCache {
  visible: boolean;
  name: string;
  level: string;
  hpWidth: string;
  hpLow: boolean;
  hpText: string;
  showRepair: boolean;
  repairLabel: string;
  repairDisabled: boolean;
  showTurret: boolean;
  turretMode: TurretMode | null;
  showBarracks: boolean;
  barracksPaused: boolean;
  droneType: DroneType | null;
  upgradeLabel: string;
  upgradeDisabled: boolean;
  canSell: boolean;
  sellLabel: string;
}

/** Ссылки на изменяемые DOM-элементы карточки выделения. */
interface SelectionDom {
  readonly cardEl: HTMLDivElement;
  readonly nameEl: HTMLElement;
  readonly levelEl: HTMLSpanElement;
  readonly closeBtn: HTMLButtonElement;
  readonly hpFillEl: HTMLDivElement;
  readonly hpTextEl: HTMLSpanElement;
  readonly repairBlockEl: HTMLDivElement;
  readonly repairBtn: HTMLButtonElement;
  readonly turretBlockEl: HTMLDivElement;
  readonly turretButtons: ReadonlyMap<TurretMode, HTMLButtonElement>;
  readonly barracksBlockEl: HTMLDivElement;
  readonly barracksPauseBtn: HTMLButtonElement;
  readonly droneButtons: ReadonlyMap<DroneType, HTMLButtonElement>;
  readonly upgradeBtn: HTMLButtonElement;
  readonly upgradeLabelEl: HTMLSpanElement;
  readonly sellBtn: HTMLButtonElement;
  readonly sellLabelEl: HTMLSpanElement;
}

/**
 * Монтирует карточку выделенного здания в `.hud` и связывает её с `HudBridge`.
 * Возвращает функцию полной очистки (отписка, снятие слушателей и удаление DOM).
 */
export function mountSelection(hudRoot: HTMLElement, bridge: HudBridge): () => void {
  const dom = createSelectionDom();
  hudRoot.appendChild(dom.cardEl);

  let currentEntityId: number | null = null;
  const cache: SelectionDomCache = {
    visible: false,
    name: "",
    level: "",
    hpWidth: "",
    hpLow: false,
    hpText: "",
    showRepair: false,
    repairLabel: "",
    repairDisabled: true,
    showTurret: false,
    turretMode: null,
    showBarracks: false,
    barracksPaused: false,
    droneType: null,
    upgradeLabel: "",
    upgradeDisabled: true,
    canSell: false,
    sellLabel: "",
  };

  const stopPointerLeak = (event: Event): void => {
    event.stopPropagation();
  };

  const handleClose = (): void => {
    bridge.dispatch({ type: "dismiss_selection" });
  };

  const handleRepair = (): void => {
    if (currentEntityId !== null) {
      bridge.dispatch({ type: "selection_repair", entityId: currentEntityId });
    }
  };

  const handleBarracksPause = (): void => {
    if (currentEntityId !== null) {
      bridge.dispatch({ type: "toggle_barracks_pause", entityId: currentEntityId });
    }
  };

  const handleUpgrade = (): void => {
    if (currentEntityId !== null) {
      bridge.dispatch({ type: "selection_upgrade", entityId: currentEntityId });
    }
  };

  const handleSell = (): void => {
    if (currentEntityId !== null) {
      bridge.dispatch({ type: "selection_sell", entityId: currentEntityId });
    }
  };

  const handleTurretClick = (event: Event): void => {
    if (currentEntityId === null) {
      return;
    }
    const mode = readDatasetValue<TurretMode>(event.target, "tmode");
    if (mode !== null) {
      bridge.dispatch({ type: "set_turret_mode", entityId: currentEntityId, mode });
    }
  };

  const handleDroneClick = (event: Event): void => {
    if (currentEntityId === null) {
      return;
    }
    const droneType = readDatasetValue<DroneType>(event.target, "drone");
    if (droneType !== null) {
      bridge.dispatch({ type: "set_barracks_drone", entityId: currentEntityId, droneType });
    }
  };

  dom.cardEl.addEventListener("pointerdown", stopPointerLeak);
  dom.closeBtn.addEventListener("click", handleClose);
  dom.repairBtn.addEventListener("click", handleRepair);
  dom.barracksPauseBtn.addEventListener("click", handleBarracksPause);
  dom.upgradeBtn.addEventListener("click", handleUpgrade);
  dom.sellBtn.addEventListener("click", handleSell);
  dom.turretBlockEl.addEventListener("click", handleTurretClick);
  dom.barracksBlockEl.addEventListener("click", handleDroneClick);

  const unsubscribe = bridge.subscribe((state) => {
    const selection = state.selection;
    currentEntityId = selection !== null ? selection.entityId : null;
    syncSelectionDom(dom, cache, selection);
  });

  return () => {
    unsubscribe();
    dom.cardEl.removeEventListener("pointerdown", stopPointerLeak);
    dom.closeBtn.removeEventListener("click", handleClose);
    dom.repairBtn.removeEventListener("click", handleRepair);
    dom.barracksPauseBtn.removeEventListener("click", handleBarracksPause);
    dom.upgradeBtn.removeEventListener("click", handleUpgrade);
    dom.sellBtn.removeEventListener("click", handleSell);
    dom.turretBlockEl.removeEventListener("click", handleTurretClick);
    dom.barracksBlockEl.removeEventListener("click", handleDroneClick);
    dom.cardEl.remove();
  };
}

/** Синхронизирует DOM карточки выделения только по реально изменившимся полям. */
function syncSelectionDom(
  dom: SelectionDom,
  cache: SelectionDomCache,
  selection: HudSelectionState | null,
): void {
  const visible = selection !== null;
  if (cache.visible !== visible) {
    cache.visible = visible;
    dom.cardEl.classList.toggle("hidden", !visible);
  }
  if (selection === null) {
    return;
  }

  const name = BUILDING_NAMES[selection.kind];
  if (cache.name !== name) {
    cache.name = name;
    dom.nameEl.textContent = name;
  }

  const level = `Ур. ${selection.level}`;
  if (cache.level !== level) {
    cache.level = level;
    dom.levelEl.textContent = level;
  }

  const maxHp = Math.max(1, selection.maxHp);
  const hpRatio = Math.max(0, Math.min(1, selection.hp / maxHp));
  const hpWidth = `${(hpRatio * 100).toFixed(1)}%`;
  if (cache.hpWidth !== hpWidth) {
    cache.hpWidth = hpWidth;
    dom.hpFillEl.style.width = hpWidth;
  }

  const hpLow = hpRatio < 0.4;
  if (cache.hpLow !== hpLow) {
    cache.hpLow = hpLow;
    dom.hpFillEl.classList.toggle("low", hpLow);
  }

  const hpText = `${Math.ceil(selection.hp)} / ${Math.ceil(selection.maxHp)} HP`;
  if (cache.hpText !== hpText) {
    cache.hpText = hpText;
    dom.hpTextEl.textContent = hpText;
  }

  const showRepair = selection.hp < selection.maxHp || selection.repairCost !== null;
  if (cache.showRepair !== showRepair) {
    cache.showRepair = showRepair;
    dom.repairBlockEl.classList.toggle("hidden", !showRepair);
  }
  if (showRepair) {
    const repairLabel =
      selection.repairCost !== null ? `Ремонт (${selection.repairCost})` : "Ремонт";
    if (cache.repairLabel !== repairLabel) {
      cache.repairLabel = repairLabel;
      dom.repairBtn.textContent = repairLabel;
    }
    const repairDisabled = !selection.canRepair || selection.repairCost === null;
    if (cache.repairDisabled !== repairDisabled) {
      cache.repairDisabled = repairDisabled;
      dom.repairBtn.disabled = repairDisabled;
    }
  }

  const showTurret = selection.kind === "turret";
  if (cache.showTurret !== showTurret) {
    cache.showTurret = showTurret;
    dom.turretBlockEl.classList.toggle("hidden", !showTurret);
  }
  if (showTurret) {
    const nextMode = selection.turretMode ?? null;
    if (cache.turretMode !== nextMode) {
      cache.turretMode = nextMode;
      for (const [mode, btn] of dom.turretButtons) {
        const active = mode === nextMode;
        btn.classList.toggle("active", active);
        btn.setAttribute("aria-pressed", String(active));
      }
    }
  }

  const barracks = selection.barracks;
  const showBarracks = selection.kind === "barracks" && barracks !== undefined;
  if (cache.showBarracks !== showBarracks) {
    cache.showBarracks = showBarracks;
    dom.barracksBlockEl.classList.toggle("hidden", !showBarracks);
  }
  if (showBarracks && barracks !== undefined) {
    if (cache.barracksPaused !== barracks.paused) {
      cache.barracksPaused = barracks.paused;
      dom.barracksPauseBtn.textContent = barracks.paused ? "▶ Пуск" : "⏸ Пауза";
      dom.barracksPauseBtn.classList.toggle("paused", barracks.paused);
      dom.barracksPauseBtn.setAttribute("aria-pressed", String(barracks.paused));
    }
    if (cache.droneType !== barracks.droneType) {
      cache.droneType = barracks.droneType;
      for (const [droneType, btn] of dom.droneButtons) {
        const active = droneType === barracks.droneType;
        btn.classList.toggle("active", active);
        btn.setAttribute("aria-pressed", String(active));
      }
    }
  }

  const upgradeLabel =
    selection.upgradeCost !== null ? `Улучшить (${selection.upgradeCost})` : "Макс. ур.";
  if (cache.upgradeLabel !== upgradeLabel) {
    cache.upgradeLabel = upgradeLabel;
    dom.upgradeLabelEl.textContent = upgradeLabel;
  }

  const upgradeDisabled = !selection.canUpgrade || selection.upgradeCost === null;
  if (cache.upgradeDisabled !== upgradeDisabled) {
    cache.upgradeDisabled = upgradeDisabled;
    dom.upgradeBtn.disabled = upgradeDisabled;
  }

  if (cache.canSell !== selection.canSell) {
    cache.canSell = selection.canSell;
    dom.sellBtn.classList.toggle("hidden", !selection.canSell);
    dom.sellBtn.disabled = !selection.canSell;
  }

  if (selection.canSell) {
    const sellLabel = `Продать (+${selection.sellRefund})`;
    if (cache.sellLabel !== sellLabel) {
      cache.sellLabel = sellLabel;
      dom.sellLabelEl.textContent = sellLabel;
    }
  }
}

/** Извлекает значение `data-<key>` с ближайшей активной кнопки при клике по блоку. */
function readDatasetValue<T extends string>(target: EventTarget | null, key: string): T | null {
  if (!(target instanceof Element)) {
    return null;
  }
  const buttonEl = target.closest<HTMLButtonElement>(`button[data-${key}]`);
  if (buttonEl === null || buttonEl.disabled) {
    return null;
  }
  const raw = buttonEl.dataset[key];
  return raw !== undefined ? (raw as T) : null;
}

/** Собирает DOM-структуру карточки выделения 1 раз при монтировании. */
function createSelectionDom(): SelectionDom {
  const cardEl = document.createElement("div");
  cardEl.className = "panel building-card hidden";
  cardEl.setAttribute("role", "region");
  cardEl.setAttribute("aria-label", "Карточка здания");

  const headEl = document.createElement("div");
  headEl.className = "building-head";

  const titleEl = document.createElement("div");
  titleEl.className = "building-title";
  const nameEl = document.createElement("strong");
  const levelEl = document.createElement("span");
  levelEl.className = "lvl-tag";
  titleEl.append(nameEl, levelEl);

  const closeBtn = document.createElement("button");
  closeBtn.type = "button";
  closeBtn.className = "icon-close-btn";
  closeBtn.title = "Закрыть";
  closeBtn.setAttribute("aria-label", "Закрыть");
  closeBtn.appendChild(createSvgIcon("M6 6l12 12M18 6L6 18", "2.4"));
  headEl.append(titleEl, closeBtn);

  const hpRowEl = document.createElement("div");
  hpRowEl.className = "bcard-hp-row";
  const hpTrackEl = document.createElement("div");
  hpTrackEl.className = "bcard-hp-track";
  const hpFillEl = document.createElement("div");
  hpFillEl.className = "bcard-hp-fill";
  hpFillEl.style.width = "100%";
  hpTrackEl.appendChild(hpFillEl);
  const hpTextEl = document.createElement("span");
  hpTextEl.className = "bcard-hp-text";
  hpRowEl.append(hpTrackEl, hpTextEl);

  const repairBlockEl = document.createElement("div");
  repairBlockEl.className = "bcard-hq hidden";
  const repairBtn = document.createElement("button");
  repairBtn.type = "button";
  repairBtn.className = "action-btn hq-regen-btn";
  repairBlockEl.appendChild(repairBtn);

  const turretBlockEl = document.createElement("div");
  turretBlockEl.className = "bcard-barracks hidden";
  const turretRowEl = document.createElement("div");
  turretRowEl.className = "barracks-units-row";
  const turretButtons = new Map<TurretMode, HTMLButtonElement>();
  for (const item of TURRET_MODES) {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "action-btn barracks-unit-btn";
    btn.dataset.tmode = item.mode;
    btn.textContent = item.label;
    btn.setAttribute("aria-pressed", "false");
    turretRowEl.appendChild(btn);
    turretButtons.set(item.mode, btn);
  }
  turretBlockEl.appendChild(turretRowEl);

  const barracksBlockEl = document.createElement("div");
  barracksBlockEl.className = "bcard-barracks hidden";
  const barracksPauseBtn = document.createElement("button");
  barracksPauseBtn.type = "button";
  barracksPauseBtn.className = "action-btn barracks-pause-btn";
  barracksPauseBtn.textContent = "⏸ Пауза";
  barracksPauseBtn.setAttribute("aria-pressed", "false");

  const droneRowEl = document.createElement("div");
  droneRowEl.className = "barracks-units-row";
  const droneButtons = new Map<DroneType, HTMLButtonElement>();
  for (const item of DRONE_TYPES) {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "action-btn barracks-unit-btn";
    btn.dataset.drone = item.droneType;
    btn.textContent = item.label;
    btn.setAttribute("aria-pressed", "false");
    droneRowEl.appendChild(btn);
    droneButtons.set(item.droneType, btn);
  }
  barracksBlockEl.append(barracksPauseBtn, droneRowEl);

  const actionsEl = document.createElement("div");
  actionsEl.className = "building-actions";

  const upgradeBtn = document.createElement("button");
  upgradeBtn.type = "button";
  upgradeBtn.className = "action-btn upgrade-btn";
  const upgradeLabelEl = document.createElement("span");
  upgradeBtn.append(
    createSvgIcon("M12 19V5M6 11l6-6 6 6", "2.4", "round"),
    upgradeLabelEl,
  );

  const sellBtn = document.createElement("button");
  sellBtn.type = "button";
  sellBtn.className = "action-btn danger-tonal";
  const sellLabelEl = document.createElement("span");
  sellBtn.append(
    createSvgIcon("M3 6h18M8 6V4h8v2M6 6l1 14h10l1-14", "2", "round"),
    sellLabelEl,
  );

  actionsEl.append(upgradeBtn, sellBtn);
  cardEl.append(headEl, hpRowEl, repairBlockEl, turretBlockEl, barracksBlockEl, actionsEl);

  return {
    cardEl,
    nameEl,
    levelEl,
    closeBtn,
    hpFillEl,
    hpTextEl,
    repairBlockEl,
    repairBtn,
    turretBlockEl,
    turretButtons,
    barracksBlockEl,
    barracksPauseBtn,
    droneButtons,
    upgradeBtn,
    upgradeLabelEl,
    sellBtn,
    sellLabelEl,
  };
}

/** Создаёт векторную иконку `24x24` без `innerHTML`. */
function createSvgIcon(
  pathData: string,
  strokeWidth: string,
  lineJoin?: "round",
): SVGSVGElement {
  const svgNs = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(svgNs, "svg");
  svg.setAttribute("class", "icon-sm");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("aria-hidden", "true");

  const path = document.createElementNS(svgNs, "path");
  path.setAttribute("d", pathData);
  path.setAttribute("fill", "none");
  path.setAttribute("stroke", "currentColor");
  path.setAttribute("stroke-width", strokeWidth);
  path.setAttribute("stroke-linecap", "round");
  if (lineJoin !== undefined) {
    path.setAttribute("stroke-linejoin", lineJoin);
  }

  svg.appendChild(path);
  return svg;
}
