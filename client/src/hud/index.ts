/**
 * Черновой DOM-HUD Шага 0.1 поверх `HudBridge`.
 * Обновляет только `textContent` заранее найденных узлов строго по битам `dirtyMask`
 * (полная адаптация визуала прототипа выполняется на Шаге B.1).
 */

import {
  HUD_DIRTY_STATS,
  HUD_DIRTY_TOOLBAR,
  HudBridge,
  HudFrameData,
  HudStatsIndex,
} from "./bridge";

function byId(id: string): HTMLElement {
  const el = document.getElementById(id);
  if (!el) {
    throw new Error(`Не найден DOM-элемент HUD: #${id}`);
  }
  return el;
}

/** Подключает черновой HUD к `HudBridge` и вешает обработчики кликов на кнопки. */
export function mountDraftHud(bridge: HudBridge): () => void {
  const modeEl = byId("hud-mode");
  const energyEl = byId("hud-energy");
  const energyCapEl = byId("hud-energy-cap");
  const incomeEl = byId("hud-income");
  const essenceEl = byId("hud-essence");
  const scoreEl = byId("hud-score");
  const supplyEl = byId("hud-supply");
  const supplyCapEl = byId("hud-supply-cap");
  const hqLvlEl = byId("hud-hq-lvl");
  const fpsEl = byId("hud-fps");
  const pingEl = byId("hud-ping");

  const btnHqUpgrade = byId("btn-hq-upgrade") as HTMLButtonElement;
  const btnCtxBase = byId("btn-ctx-base") as HTMLButtonElement;
  const btnCtxDrones = byId("btn-ctx-drones") as HTMLButtonElement;
  const btnAutoReinforce = byId("btn-auto-reinforce") as HTMLButtonElement;
  const btnRecallHome = byId("btn-recall-home") as HTMLButtonElement;

  btnHqUpgrade.addEventListener("click", () => bridge.getActions().quickUpgradeHq());
  btnCtxBase.addEventListener("click", () => bridge.getActions().selectContext("base"));
  btnCtxDrones.addEventListener("click", () => bridge.getActions().selectContext("drones"));
  btnAutoReinforce.addEventListener("click", () => bridge.getActions().toggleAutoReinforce());
  btnRecallHome.addEventListener("click", () => bridge.getActions().recallHome());

  const onFrame = (frame: HudFrameData) => {
    if ((frame.dirtyMask & HUD_DIRTY_STATS) !== 0) {
      const s = frame.stats;
      modeEl.textContent = frame.modeLabel;
      energyEl.textContent = String(Math.floor(s[HudStatsIndex.Energy]));
      energyCapEl.textContent = String(Math.floor(s[HudStatsIndex.EnergyCap]));
      incomeEl.textContent = String(Math.floor(s[HudStatsIndex.IncomePerSec]));
      essenceEl.textContent = String(Math.floor(s[HudStatsIndex.Essence]));
      scoreEl.textContent = String(Math.floor(s[HudStatsIndex.Score]));
      supplyEl.textContent = String(Math.floor(s[HudStatsIndex.SupplyUsed]));
      supplyCapEl.textContent = String(Math.floor(s[HudStatsIndex.SupplyCap]));
      hqLvlEl.textContent = String(Math.floor(s[HudStatsIndex.HqLevel]));
      fpsEl.textContent = String(Math.floor(s[HudStatsIndex.Fps]));
      pingEl.textContent = String(Math.floor(s[HudStatsIndex.PingMs]));
    }

    if ((frame.dirtyMask & HUD_DIRTY_TOOLBAR) !== 0) {
      const tb = frame.toolbar;
      btnCtxDrones.disabled = !tb.dronesButtonEnabled;
      btnRecallHome.disabled = !tb.recallButtonEnabled;
      btnAutoReinforce.textContent = tb.autoReinforce
        ? "Автоподкрепление: Вкл"
        : "Автоподкрепление: Выкл";
    }
  };

  return bridge.subscribe(onFrame);
}
