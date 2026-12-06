import "./hud.css";
import { HudActionCode, HudTool, type HudState, type OnHudAction } from "./types.js";

export interface HudOptions {
  onHudAction: OnHudAction;
  isMock?: boolean;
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
  { tool: HudTool.Select, label: "Select", hotkey: "1" },
  { tool: HudTool.Generator, label: "Generator", hotkey: "2" },
  { tool: HudTool.Turret, label: "Turret", hotkey: "3" },
  { tool: HudTool.Barracks, label: "Barracks", hotkey: "4" },
  { tool: HudTool.Upgrade, label: "Upgrade", hotkey: "U" },
  { tool: HudTool.Repair, label: "Repair", hotkey: "R" },
  { tool: HudTool.Sell, label: "Sell", hotkey: "X" },
];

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

function formatDuration(totalSec: number): string {
  const sec = Math.max(0, Math.floor(totalSec));
  const m = Math.floor(sec / 60);
  const s = sec % 60;
  return `${m}:${String(s).padStart(2, "0")}`;
}

export function mountHud(root: HTMLElement, options: HudOptions): HudHandle {
  const { onHudAction, isMock = false } = options;

  const container = el("div", "stratio-hud");

  // Top-left: Energy + Score
  const topLeft = el("div", "hud-panel hud-top-left");
  const energyStat = el("div", "hud-stat");
  energyStat.append(el("span", "hud-stat-label", "Energy"));
  const energyValue = el("span", "hud-stat-value", "0 / 0");
  const energyIncome = el("span", "hud-stat-sub", "+0/s");
  energyStat.append(energyValue, energyIncome);

  const overcapBadge = el("span", "hud-badge hud-badge--warn hud-hidden", "Overcap");

  const scoreStat = el("div", "hud-stat");
  scoreStat.append(el("span", "hud-stat-label", "Score"));
  const scoreValue = el("span", "hud-stat-value", "0");
  scoreStat.append(scoreValue);

  topLeft.append(energyStat, overcapBadge, scoreStat);

  // Top-right: FPS, RTT, optional MOCK badge
  const topRight = el("div", "hud-panel hud-top-right");
  const fpsValue = el("span", undefined, "FPS --");
  const rttValue = el("span", undefined, "RTT -- ms");
  topRight.append(fpsValue, rttValue);
  if (isMock) {
    topRight.append(el("span", "hud-badge hud-badge--mock", "Mock"));
  }

  // Bottom-center: Toolbar + Squad controls
  const toolbar = el("div", "hud-panel hud-toolbar");
  const toolButtonMap = new Map<HudTool, HTMLButtonElement>();

  for (const def of TOOL_BUTTONS) {
    const btn = el("button", "hud-btn");
    btn.type = "button";
    btn.append(el("span", undefined, def.label), el("span", "hud-hotkey", def.hotkey));
    btn.addEventListener("click", () => {
      onHudAction(HudActionCode.SelectTool, def.tool);
    });
    toolButtonMap.set(def.tool, btn);
    toolbar.append(btn);
  }

  toolbar.append(el("div", "hud-divider"));

  const autoReinforceBtn = el("button", "hud-btn", "Auto: OFF");
  autoReinforceBtn.type = "button";
  let currentAutoReinforce = false;
  autoReinforceBtn.addEventListener("click", () => {
    onHudAction(HudActionCode.ToggleAutoReinforce, currentAutoReinforce ? 0 : 1);
  });

  const squadLabel = el("span", "hud-stat-sub", "Squad 0/0");

  const sendSquadBtn = el("button", "hud-btn", "Attack");
  sendSquadBtn.type = "button";
  sendSquadBtn.addEventListener("click", () => {
    onHudAction(HudActionCode.SendSquad, 0);
  });

  const recallSquadBtn = el("button", "hud-btn", "Recall");
  recallSquadBtn.type = "button";
  recallSquadBtn.addEventListener("click", () => {
    onHudAction(HudActionCode.RecallSquad, 0);
  });

  toolbar.append(autoReinforceBtn, squadLabel, sendSquadBtn, recallSquadBtn);

  // Bottom-right: Selected building card
  const selectedCard = el("div", "hud-panel hud-selected hud-hidden");
  const selectedHeader = el("div", "hud-selected-header");
  const selectedTitle = el("span", "hud-selected-title", "");
  const selectedPaused = el("span", "hud-badge hud-badge--warn hud-hidden", "Paused");
  selectedHeader.append(selectedTitle, selectedPaused);

  const selectedHpText = el("span", "hud-stat-sub", "HP 0 / 0");
  const hpTrack = el("div", "hud-hp-track");
  const hpFill = el("div", "hud-hp-fill");
  hpTrack.append(hpFill);

  const selectedActions = el("div", "hud-selected-actions");
  const upgradeBtn = el("button", "hud-btn", "Upgrade");
  upgradeBtn.type = "button";
  upgradeBtn.addEventListener("click", () => {
    onHudAction(HudActionCode.UpgradeSelected, 0);
  });

  const repairBtn = el("button", "hud-btn", "Repair");
  repairBtn.type = "button";
  repairBtn.addEventListener("click", () => {
    onHudAction(HudActionCode.RepairSelected, 0);
  });

  const sellBtn = el("button", "hud-btn hud-btn--danger", "Sell");
  sellBtn.type = "button";
  sellBtn.addEventListener("click", () => {
    onHudAction(HudActionCode.SellSelected, 0);
  });

  selectedActions.append(upgradeBtn, repairBtn, sellBtn);
  selectedCard.append(selectedHeader, selectedHpText, hpTrack, selectedActions);

  // Center modal: GameOver
  const gameOverBackdrop = el("div", "hud-modal-backdrop hud-hidden");
  const gameOverModal = el("div", "hud-panel hud-modal");
  const gameOverHeading = el("h2", undefined, "Core Destroyed");
  const gameOverGrid = el("div", "hud-modal-grid");
  const killerLabel = el("span", undefined, "Destroyed by:");
  const killerValue = el("strong", undefined, "-");
  const survivalLabel = el("span", undefined, "Survived:");
  const survivalValue = el("strong", undefined, "0:00");
  const finalScoreLabel = el("span", undefined, "Score:");
  const finalScoreValue = el("strong", undefined, "0");
  const statsLabel = el("span", undefined, "Built / Killed:");
  const statsValue = el("strong", undefined, "0 / 0");
  gameOverGrid.append(
    killerLabel,
    killerValue,
    survivalLabel,
    survivalValue,
    finalScoreLabel,
    finalScoreValue,
    statsLabel,
    statsValue,
  );

  const respawnBtn = el("button", "hud-btn hud-btn--primary", "Respawn");
  respawnBtn.type = "button";
  respawnBtn.addEventListener("click", () => {
    onHudAction(HudActionCode.Respawn, 0);
  });

  gameOverModal.append(gameOverHeading, gameOverGrid, respawnBtn);
  gameOverBackdrop.append(gameOverModal);

  container.append(topLeft, topRight, toolbar, selectedCard, gameOverBackdrop);
  root.append(container);

  function update(state: HudState): void {
    energyValue.textContent = `${Math.floor(state.energy)} / ${Math.floor(state.energyCap)}`;
    const sign = state.energyIncome >= 0 ? "+" : "";
    energyIncome.textContent = `${sign}${state.energyIncome.toFixed(1)}/s`;
    overcapBadge.classList.toggle("hud-hidden", !state.isOvercap);

    scoreValue.textContent = String(Math.floor(state.score));
    fpsValue.textContent = `FPS ${Math.round(state.fps)}`;
    rttValue.textContent = `RTT ${Math.round(state.rttMs)} ms`;

    for (const [tool, btn] of toolButtonMap) {
      btn.classList.toggle("hud-btn--active", state.activeTool === tool);
    }

    currentAutoReinforce = state.autoReinforce;
    autoReinforceBtn.textContent = state.autoReinforce ? "Auto: ON" : "Auto: OFF";
    autoReinforceBtn.classList.toggle("hud-btn--active", state.autoReinforce);
    squadLabel.textContent = `Squad ${state.squadCount}/${state.squadCap}`;

    const sel = state.selected;
    if (sel) {
      selectedCard.classList.remove("hud-hidden");
      selectedTitle.textContent = `${sel.kind} Lv.${sel.level}/${sel.maxLevel}`;
      selectedPaused.classList.toggle("hud-hidden", !sel.isPaused);
      selectedHpText.textContent = `HP ${Math.ceil(sel.hp)} / ${Math.ceil(sel.maxHp)}`;
      const hpPct = sel.maxHp > 0 ? Math.max(0, Math.min(100, (sel.hp / sel.maxHp) * 100)) : 0;
      hpFill.style.width = `${hpPct.toFixed(1)}%`;

      upgradeBtn.disabled = sel.upgradeCost === null || state.energy < sel.upgradeCost;
      upgradeBtn.textContent = sel.upgradeCost !== null ? `Up (${sel.upgradeCost})` : "Max";

      repairBtn.disabled = !sel.canRepair;
      sellBtn.disabled = sel.sellRefund === null;
      sellBtn.textContent = sel.sellRefund !== null ? `Sell (+${sel.sellRefund})` : "Sell";
    } else {
      selectedCard.classList.add("hud-hidden");
    }

    const go = state.gameOver;
    if (go) {
      gameOverBackdrop.classList.remove("hud-hidden");
      killerValue.textContent = go.killerName;
      survivalValue.textContent = formatDuration(go.survivalSec);
      finalScoreValue.textContent = String(Math.floor(go.score));
      statsValue.textContent = `${go.modulesBuilt} / ${go.dronesKilled}`;
    } else {
      gameOverBackdrop.classList.add("hud-hidden");
    }
  }

  function dispose(): void {
    container.remove();
  }

  return { update, dispose };
}
