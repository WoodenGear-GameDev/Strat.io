// Внутриигровой DOM-HUD: ресурсы, раскрывающаяся отладка (DBG), тулбар с иконками,
// карточка выбранного здания и экран окончания матча.

import "./hud.css";
import { createMinimapWidget } from "./minimap.js";
import {
  HudActionCode,
  HudTool,
  type BuildingKind,
  type HudState,
  type OnHudAction,
} from "./types.js";

export interface HudOptions {
  onHudAction: OnHudAction;
  isMock?: boolean;
  onReturnToLobby?: () => void;
}

export interface HudHandle {
  update: (state: HudState) => void;
  dispose: () => void;
}

interface ToolButtonDef {
  tool: HudTool;
  label: string;
  hotkey: string;
}

const TOOL_BUTTONS: readonly ToolButtonDef[] = [
  { tool: HudTool.Generator, label: "Генератор", hotkey: "1" },
  { tool: HudTool.Turret, label: "Турель", hotkey: "2" },
  { tool: HudTool.Barracks, label: "Дроны", hotkey: "3" },
  { tool: HudTool.Upgrade, label: "Улучшить", hotkey: "U" },
  { tool: HudTool.Repair, label: "Ремонт", hotkey: "R" },
  { tool: HudTool.Sell, label: "Снести", hotkey: "X" },
];

const BUILDING_LABELS: Record<BuildingKind, string> = {
  core: "Ядро",
  generator: "Генератор",
  turret: "Турель",
  barracks: "Казарма",
};

const SVG_NS = "http://www.w3.org/2000/svg";

function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  className?: string,
  text?: string,
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (className) {
    node.className = className;
  }
  if (text !== undefined) {
    node.textContent = text;
  }
  return node;
}

function svgEl<K extends keyof SVGElementTagNameMap>(
  tag: K,
  attrs: Record<string, string>,
): SVGElementTagNameMap[K] {
  const node = document.createElementNS(SVG_NS, tag);
  for (const [key, value] of Object.entries(attrs)) {
    node.setAttribute(key, value);
  }
  return node;
}

function createToolSvg(tool: HudTool): SVGSVGElement {
  const svg = svgEl("svg", {
    viewBox: "0 0 24 24",
    fill: "none",
    class: "hud-tool-svg",
    "aria-hidden": "true",
  });

  switch (tool) {
    case HudTool.Select:
      svg.append(
        svgEl("path", {
          d: "M6 4l12 7.5-5.4 1.6L10.8 18.5 6 4z",
          fill: "currentColor",
        }),
      );
      break;
    case HudTool.Generator:
      svg.append(
        svgEl("circle", {
          cx: "12",
          cy: "12",
          r: "8.5",
          stroke: "currentColor",
          "stroke-width": "2",
        }),
        svgEl("polygon", {
          points: "12,6.5 16,12 12,17.5 8,12",
          fill: "currentColor",
        }),
      );
      break;
    case HudTool.Turret:
      svg.append(
        svgEl("circle", {
          cx: "10.5",
          cy: "12",
          r: "6.5",
          stroke: "currentColor",
          "stroke-width": "2.2",
        }),
        svgEl("path", {
          d: "M15.5 9.5h6v5h-6",
          fill: "currentColor",
        }),
        svgEl("circle", {
          cx: "10.5",
          cy: "12",
          r: "2.2",
          fill: "currentColor",
        }),
      );
      break;
    case HudTool.Barracks:
      svg.append(
        svgEl("polygon", {
          points: "12,3.5 20.5,12 12,20.5 3.5,12",
          stroke: "currentColor",
          "stroke-width": "2",
          "stroke-linejoin": "round",
        }),
        svgEl("path", {
          d: "M9.5 13.5L12 10.5l2.5 3",
          stroke: "currentColor",
          "stroke-width": "2",
          "stroke-linecap": "round",
          "stroke-linejoin": "round",
        }),
      );
      break;
    case HudTool.Upgrade:
      svg.append(
        svgEl("path", {
          d: "M12 19V5M6 11l6-6 6 6",
          stroke: "currentColor",
          "stroke-width": "2.3",
          "stroke-linecap": "round",
          "stroke-linejoin": "round",
        }),
      );
      break;
    case HudTool.Repair:
      svg.append(
        svgEl("path", {
          d: "M15.7 5.8a4.2 4.2 0 0 0-5.4 5.4l-5.6 5.6a1.65 1.65 0 0 0 2.3 2.3l5.6-5.6a4.2 4.2 0 0 0 5.4-5.4l-2.3 2.3-2.3-2.3 2.3-2.3z",
          stroke: "currentColor",
          "stroke-width": "1.9",
          "stroke-linecap": "round",
          "stroke-linejoin": "round",
        }),
      );
      break;
    case HudTool.Sell:
      svg.append(
        svgEl("path", {
          d: "M3 6h18M8 6V4h8v2M6 6l1 14h10l1-14",
          stroke: "currentColor",
          "stroke-width": "2",
          "stroke-linecap": "round",
          "stroke-linejoin": "round",
        }),
      );
      break;
  }

  return svg;
}

function createStripIcon(kind: "energy" | "score" | "squad" | "core"): SVGSVGElement {
  const svg = svgEl("svg", {
    viewBox: "0 0 24 24",
    fill: "none",
    class: "hud-strip-ico",
    "aria-hidden": "true",
  });

  switch (kind) {
    case "energy":
      svg.append(
        svgEl("path", {
          d: "M13 2L4.5 13.5H11L10 22l9.5-11.5H13L13 2z",
          fill: "currentColor",
        }),
      );
      break;
    case "score":
      svg.append(
        svgEl("polygon", {
          points: "12,3 20,12 12,21 4,12",
          stroke: "currentColor",
          "stroke-width": "2",
        }),
      );
      break;
    case "squad":
      svg.append(
        svgEl("polygon", {
          points: "12,4 20,19 12,15 4,19",
          fill: "currentColor",
        }),
      );
      break;
    case "core":
      svg.append(
        svgEl("polygon", {
          points: "12,3 20,7.5 20,16.5 12,21 4,16.5 4,7.5",
          fill: "currentColor",
        }),
      );
      break;
  }

  return svg;
}

function formatDuration(totalSec: number): string {
  const sec = Math.max(0, Math.floor(totalSec));
  const m = Math.floor(sec / 60);
  const s = sec % 60;
  return `${m}:${String(s).padStart(2, "0")}`;
}

function createGameOverEmblem(): HTMLElement {
  const wrap = el("div", "hud-gameover-emblem");
  wrap.setAttribute("aria-hidden", "true");

  const svg = svgEl("svg", {
    viewBox: "0 0 48 48",
    width: "40",
    height: "40",
    fill: "none",
  });

  svg.append(
    svgEl("polygon", {
      points: "24,6 40,15 40,33 24,42 8,33 8,15",
      fill: "currentColor",
      "fill-opacity": "0.14",
      stroke: "currentColor",
      "stroke-width": "2.4",
      "stroke-linejoin": "round",
    }),
    svgEl("path", {
      d: "M18 18l12 12M30 18L18 30",
      stroke: "currentColor",
      "stroke-width": "2.6",
      "stroke-linecap": "round",
    }),
  );

  wrap.append(svg);
  return wrap;
}

function createGameOverTile(label: string, initialValue: string): {
  tile: HTMLElement;
  valueEl: HTMLElement;
} {
  const tile = el("div", "hud-go-tile");
  const labelEl = el("span", undefined, label);
  const valueEl = el("strong", undefined, initialValue);
  tile.append(labelEl, valueEl);
  return { tile, valueEl };
}

export function mountHud(root: HTMLElement, options: HudOptions): HudHandle {
  const { onHudAction, isMock = false, onReturnToLobby } = options;

  const container = el("div", "stratio-hud");

  // Верхний левый стек: ресурсы с иконками + кнопка DBG + раскрывающаяся плашка FPS/RTT
  const topLeftStack = el("div", "hud-top-left-stack");
  const topLeft = el("div", "hud-panel hud-top-left");

  const energyRow = el("div", "hud-strip-item hud-strip-energy");
  energyRow.title = "Энергия и скорость восполнения";
  const energyValue = el("strong", undefined, "0 / 0");
  const energyIncome = el("span", "hud-stat-sub", "+0/с");
  const overcapBadge = el("span", "hud-badge hud-badge--warn hud-hidden", "Перегруз");
  energyRow.append(createStripIcon("energy"), energyValue, energyIncome, overcapBadge);

  const scoreRow = el("div", "hud-strip-item hud-strip-score");
  scoreRow.title = "Счёт";
  const scoreValue = el("strong", undefined, "0");
  scoreRow.append(createStripIcon("score"), scoreValue);

  const squadRow = el("div", "hud-strip-item hud-strip-squad");
  squadRow.title = "Дроны / Лимит";
  const squadTopValue = el("strong", undefined, "0 / 0");
  squadRow.append(createStripIcon("squad"), squadTopValue);

  const coreRow = el("div", "hud-strip-item hud-strip-core");
  coreRow.append(createStripIcon("core"), el("span", undefined, "Ядро "), el("strong", undefined, "1"));

  topLeft.append(energyRow, scoreRow, squadRow, coreRow);

  const dbgRow = el("div", "hud-dbg-row");
  const dbgToggleBtn = el("button", "hud-btn hud-dbg-toggle");
  dbgToggleBtn.type = "button";
  dbgToggleBtn.title = "Отладка";
  dbgToggleBtn.setAttribute("aria-pressed", "false");
  dbgToggleBtn.append(el("span", "hud-dbg-dot"), el("span", undefined, "DBG"));
  dbgRow.append(dbgToggleBtn);
  if (isMock) {
    dbgRow.append(el("span", "hud-badge hud-badge--mock", "Mock"));
  }

  const debugPanel = el("div", "hud-panel hud-debug-panel hud-hidden");
  const fpsItem = el("span", "hud-debug-item");
  const fpsValue = el("strong", undefined, "--");
  fpsItem.append("FPS ", fpsValue);
  const rttItem = el("span", "hud-debug-item");
  const rttValue = el("strong", undefined, "--");
  rttItem.append("RTT ", rttValue, " мс");
  debugPanel.append(fpsItem, rttItem);

  let debugOpen = false;
  dbgToggleBtn.addEventListener("click", () => {
    debugOpen = !debugOpen;
    dbgToggleBtn.classList.toggle("hud-btn--active", debugOpen);
    dbgToggleBtn.setAttribute("aria-pressed", String(debugOpen));
    debugPanel.classList.toggle("hud-hidden", !debugOpen);
  });

  topLeftStack.append(topLeft, dbgRow, debugPanel);

  // Нижний тулбар с иконками и подписями
  const toolbar = el("div", "hud-panel hud-toolbar");
  const toolButtonMap = new Map<HudTool, HTMLButtonElement>();
  let currentActiveTool = HudTool.Select;

  for (const def of TOOL_BUTTONS) {
    const btn = el("button", "hud-btn hud-tool-tile");
    btn.type = "button";
    btn.title = `${def.label} [${def.hotkey}]`;
    btn.append(
      el("span", "hud-hotkey", def.hotkey),
      createToolSvg(def.tool),
      el("span", undefined, def.label),
    );
    btn.addEventListener("click", () => {
      const nextTool = currentActiveTool === def.tool ? HudTool.Select : def.tool;
      onHudAction(HudActionCode.SelectTool, nextTool);
    });
    toolButtonMap.set(def.tool, btn);
    toolbar.append(btn);
  }

  // Полоса управления отрядом над тулбаром (в стиле squad-bar прототипа)
  const squadBar = el("div", "hud-squad-bar");

  const sendSquadBtn = el("button", "hud-btn", "Дроны · 0/0");
  sendSquadBtn.type = "button";
  sendSquadBtn.title = "Отправить отряд в атаку";
  sendSquadBtn.addEventListener("click", () => {
    onHudAction(HudActionCode.SendSquad, 0);
  });

  const autoReinforceBtn = el("button", "hud-btn", "↻ Подкреп");
  autoReinforceBtn.type = "button";
  autoReinforceBtn.title = "Автоподкрепление отряда";
  let currentAutoReinforce = false;
  autoReinforceBtn.addEventListener("click", () => {
    onHudAction(HudActionCode.ToggleAutoReinforce, currentAutoReinforce ? 0 : 1);
  });

  const recallSquadBtn = el("button", "hud-btn", "⌂ Домой");
  recallSquadBtn.type = "button";
  recallSquadBtn.title = "Отозвать отряд на базу";
  recallSquadBtn.addEventListener("click", () => {
    onHudAction(HudActionCode.RecallSquad, 0);
  });

  squadBar.append(sendSquadBtn, autoReinforceBtn, recallSquadBtn);

  // Контекстная карточка выбранного здания над полосой отряда (1 в 1 с прототипом)
  const selectedCard = el("div", "hud-panel hud-selected hud-hidden");
  const selectedHeader = el("div", "hud-selected-header");
  const selectedTitleGroup = el("div", "hud-selected-title-group");
  const selectedTitle = el("strong", "hud-selected-title", "");
  const selectedLevelTag = el("span", "hud-lvl-tag", "Ур. 1");
  selectedTitleGroup.append(selectedTitle, selectedLevelTag);
  const selectedPaused = el("span", "hud-badge hud-badge--warn hud-hidden", "Пауза");
  selectedHeader.append(selectedTitleGroup, selectedPaused);

  const hpRow = el("div", "hud-hp-row");
  const hpTrack = el("div", "hud-hp-track");
  const hpFill = el("div", "hud-hp-fill");
  hpTrack.append(hpFill);
  const selectedHpText = el("span", "hud-hp-text", "0 / 0 HP");
  hpRow.append(hpTrack, selectedHpText);

  const selectedActions = el("div", "hud-selected-actions");
  const upgradeBtn = el("button", "hud-btn hud-btn--active", "↑ Улучшить");
  upgradeBtn.type = "button";
  upgradeBtn.addEventListener("click", () => {
    onHudAction(HudActionCode.UpgradeSelected, 0);
  });

  const repairBtn = el("button", "hud-btn", "Ремонт");
  repairBtn.type = "button";
  repairBtn.addEventListener("click", () => {
    onHudAction(HudActionCode.RepairSelected, 0);
  });

  const sellBtn = el("button", "hud-btn hud-btn--danger", "Продать");
  sellBtn.type = "button";
  sellBtn.addEventListener("click", () => {
    onHudAction(HudActionCode.SellSelected, 0);
  });

  selectedActions.append(upgradeBtn, repairBtn, sellBtn);
  selectedCard.append(selectedHeader, hpRow, selectedActions);

  // Экран смерти (GameOver)
  const gameOverBackdrop = el("div", "hud-modal-backdrop hud-hidden");
  const gameOverModal = el("div", "hud-gameover-card");
  const gameOverHeading = el("h2", undefined, "Ядро уничтожено");
  const gameOverSub = el("p", "hud-gameover-sub", "Итоги орбитального сражения");
  const killerRow = el("div", "hud-gameover-killer");
  const killerValue = el("strong", undefined, "-");
  killerRow.append("Уничтожил: ", killerValue);

  const gameOverGrid = el("div", "hud-go-grid");
  const scoreTile = createGameOverTile("Счёт", "0");
  const survivalTile = createGameOverTile("Время жизни", "0:00");
  const builtTile = createGameOverTile("Построено", "0");
  const killedTile = createGameOverTile("Убито дронов", "0");
  gameOverGrid.append(
    scoreTile.tile,
    survivalTile.tile,
    builtTile.tile,
    killedTile.tile,
  );

  const gameOverActions = el("div", "hud-gameover-actions");
  const respawnBtn = el("button", "hud-btn hud-btn--primary", "Играть снова");
  respawnBtn.type = "button";
  respawnBtn.addEventListener("click", () => {
    onHudAction(HudActionCode.Respawn, 0);
  });
  gameOverActions.append(respawnBtn);

  if (onReturnToLobby) {
    const lobbyBtn = el("button", "hud-btn", "В лобби");
    lobbyBtn.type = "button";
    lobbyBtn.addEventListener("click", onReturnToLobby);
    gameOverActions.append(lobbyBtn);
  }

  gameOverModal.append(
    createGameOverEmblem(),
    gameOverHeading,
    gameOverSub,
    killerRow,
    gameOverGrid,
    gameOverActions,
  );
  gameOverBackdrop.append(gameOverModal);

  // Правый верхний угол: сворачиваемый «Топ матча»
  const lbPanel = el("div", "hud-panel hud-lb-panel hud-hidden");
  const lbHeader = el("div", "hud-lb-header");
  const lbTitle = el("span", "hud-lb-title");
  const trophySvg = svgEl("svg", { viewBox: "0 0 24 24", fill: "none", "aria-hidden": "true" });
  trophySvg.append(
    svgEl("path", {
      d: "M7 4h10v5a5 5 0 0 1-10 0V4z",
      stroke: "currentColor",
      "stroke-width": "2",
      "stroke-linejoin": "round",
    }),
    svgEl("path", {
      d: "M7 6H4v2a3 3 0 0 0 3 3M17 6h3v2a3 3 0 0 1-3 3M12 14v5M8 19h8",
      stroke: "currentColor",
      "stroke-width": "2",
      "stroke-linecap": "round",
    }),
  );
  lbTitle.append(trophySvg, el("span", undefined, "Топ матча"));

  const lbToggleBtn = el("button", "hud-btn hud-lb-toggle");
  lbToggleBtn.type = "button";
  lbToggleBtn.title = "Свернуть / развернуть топ";
  lbToggleBtn.setAttribute("aria-expanded", "true");
  const chevronSvg = svgEl("svg", { viewBox: "0 0 24 24", fill: "none", "aria-hidden": "true" });
  chevronSvg.append(
    svgEl("path", {
      d: "M6 15l6-6 6 6",
      stroke: "currentColor",
      "stroke-width": "2.2",
      "stroke-linecap": "round",
      "stroke-linejoin": "round",
    }),
  );
  lbToggleBtn.append(chevronSvg);

  let lbCollapsed = false;
  lbToggleBtn.addEventListener("click", () => {
    lbCollapsed = !lbCollapsed;
    lbPanel.classList.toggle("is-collapsed", lbCollapsed);
    lbToggleBtn.setAttribute("aria-expanded", String(!lbCollapsed));
  });

  lbHeader.append(lbTitle, lbToggleBtn);
  const lbList = el("ol", "hud-lb-list");
  lbPanel.append(lbHeader, lbList);

  const minimap = createMinimapWidget();

  container.append(
    topLeftStack,
    lbPanel,
    squadBar,
    toolbar,
    selectedCard,
    minimap.canvas,
    gameOverBackdrop,
  );
  root.append(container);

  function update(state: HudState): void {
    energyValue.textContent = `${Math.floor(state.energy)} / ${Math.floor(state.energyCap)}`;
    const sign = state.energyIncome >= 0 ? "+" : "";
    energyIncome.textContent = `${sign}${state.energyIncome.toFixed(1)}/с`;
    overcapBadge.classList.toggle("hud-hidden", !state.isOvercap);

    scoreValue.textContent = String(Math.floor(state.score));
    squadTopValue.textContent = `${state.squadCount} / ${state.squadCap}`;
    fpsValue.textContent = String(Math.round(state.fps));
    rttValue.textContent = String(Math.round(state.rttMs));

    const entries = state.matchLeaderboard;
    if (entries && entries.length > 0) {
      lbPanel.classList.remove("hud-hidden");
      const rows: HTMLLIElement[] = [];
      entries.forEach((entry, index) => {
        const li = el("li", entry.isSelf ? "hud-lb-row is-self" : "hud-lb-row");
        li.append(
          el("span", undefined, String(index + 1)),
          el("span", "hud-lb-name", entry.name),
          el("span", "hud-lb-score", String(Math.floor(entry.score))),
        );
        rows.push(li);
      });
      lbList.replaceChildren(...rows);
    } else {
      lbPanel.classList.add("hud-hidden");
    }

    currentActiveTool = state.activeTool;
    for (const [tool, btn] of toolButtonMap) {
      btn.classList.toggle("hud-btn--active", state.activeTool === tool);
    }

    currentAutoReinforce = state.autoReinforce;
    sendSquadBtn.textContent = `Дроны · ${state.squadCount}/${state.squadCap}`;
    autoReinforceBtn.classList.toggle("hud-btn--active", state.autoReinforce);

    const sel = state.selected;
    if (sel) {
      selectedCard.classList.remove("hud-hidden");
      selectedTitle.textContent = BUILDING_LABELS[sel.kind];
      selectedLevelTag.textContent = `Ур. ${sel.level}/${sel.maxLevel}`;
      selectedPaused.classList.toggle("hud-hidden", !sel.isPaused);
      selectedHpText.textContent = `${Math.ceil(sel.hp)} / ${Math.ceil(sel.maxHp)} HP`;
      const hpPct = sel.maxHp > 0 ? Math.max(0, Math.min(100, (sel.hp / sel.maxHp) * 100)) : 0;
      hpFill.style.width = `${hpPct.toFixed(1)}%`;

      upgradeBtn.disabled = sel.upgradeCost === null || state.energy < sel.upgradeCost;
      upgradeBtn.textContent =
        sel.upgradeCost !== null ? `↑ Улучшить (${sel.upgradeCost})` : "Макс";

      repairBtn.disabled = !sel.canRepair;
      sellBtn.disabled = sel.sellRefund === null;
      sellBtn.textContent = sel.sellRefund !== null ? `Продать (+${sel.sellRefund})` : "Продать";
    } else {
      selectedCard.classList.add("hud-hidden");
    }

    const go = state.gameOver;
    if (go) {
      gameOverBackdrop.classList.remove("hud-hidden");
      killerValue.textContent = go.killerName;
      survivalTile.valueEl.textContent = formatDuration(go.survivalSec);
      scoreTile.valueEl.textContent = String(Math.floor(go.score));
      builtTile.valueEl.textContent = String(go.modulesBuilt);
      killedTile.valueEl.textContent = String(go.dronesKilled);
    } else {
      gameOverBackdrop.classList.add("hud-hidden");
    }

    minimap.update(state.minimap);
  }

  function dispose(): void {
    minimap.dispose();
    container.remove();
  }

  return { update, dispose };
}
