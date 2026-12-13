/**
 * Привязка DOM-структуры HUD к `HudBridge` (`docs/client_and_controls.md` §2).
 * Никакой игровой логики: только обновление `textContent`/`hidden`/`disabled`/`classList` с `prev !== next`.
 */
import type { SelectedCardView, UiState } from "../renderer/types";
import type { HudActions, HudBridge } from "./bridge";

const BUILD_TOOL_LABELS = ["1 Ген", "2 Тур", "3 Каз", "4 Узел", "5 Движ"];

/** Монтирует все DOM-элементы HUD и возвращает `HudBridge` для периодического `sync(state)`. */
export function mountHudPanel(actions: HudActions): HudBridge {
  const byId = <T extends HTMLElement>(id: string): T => document.getElementById(id) as T;

  const vignetteEl = byId<HTMLDivElement>("damage-vignette");
  const resourcesEl = byId<HTMLDivElement>("hud-resources");
  const btnUpgradeHq = byId<HTMLButtonElement>("btn-upgrade-hq");
  const btnDbgToggle = byId<HTMLButtonElement>("btn-dbg-toggle");
  const dbgPanel = byId<HTMLDivElement>("hud-dbg");

  const lbWrap = byId<HTMLDivElement>("hud-lb-wrap");
  const btnLbToggle = byId<HTMLButtonElement>("btn-lb-toggle");
  const leaderboardEl = byId<HTMLDivElement>("hud-leaderboard");

  const toastEl = byId<HTMLDivElement>("toast");
  const confirmBar = byId<HTMLDivElement>("confirm-bar");
  const confirmText = byId<HTMLSpanElement>("confirm-text");
  const btnConfirmTp = byId<HTMLButtonElement>("btn-confirm-tp");
  const btnCancelTp = byId<HTMLButtonElement>("btn-cancel-tp");

  const cardEl = byId<HTMLDivElement>("building-card");
  const cardTitle = byId<HTMLSpanElement>("card-title");
  const cardHpText = byId<HTMLSpanElement>("card-hp-text");
  const cardHpFill = byId<HTMLDivElement>("card-hp-fill");
  const cardBarracks = byId<HTMLDivElement>("card-barracks");
  const btnBarracksPause = byId<HTMLButtonElement>("btn-barracks-pause");
  const droneKindBtns = Array.from(document.querySelectorAll<HTMLButtonElement>("[data-drone-kind]"));
  const cardTurret = byId<HTMLDivElement>("card-turret");
  const turretModeBtns = Array.from(document.querySelectorAll<HTMLButtonElement>("[data-turret-mode]"));
  const btnCardUpgrade = byId<HTMLButtonElement>("btn-card-upgrade");
  const btnCardRepair = byId<HTMLButtonElement>("btn-card-repair");
  const btnCardSell = byId<HTMLButtonElement>("btn-card-sell");

  const btnBase = byId<HTMLButtonElement>("btn-base");
  const btnDrones = byId<HTMLButtonElement>("btn-drones");
  const btnAuto = byId<HTMLButtonElement>("btn-auto");
  const btnHome = byId<HTMLButtonElement>("btn-home");
  const btnTp = byId<HTMLButtonElement>("btn-tp");
  const toolBtns = Array.from(document.querySelectorAll<HTMLButtonElement>("[data-tool]"));

  const gameOverOverlay = byId<HTMLDivElement>("gameover-overlay");
  const gameOverStats = byId<HTMLDivElement>("gameover-stats");
  const btnRespawn = byId<HTMLButtonElement>("btn-respawn");

  let dbgOpen = false;
  let lbCollapsed = false;

  btnDbgToggle.addEventListener("click", () => {
    dbgOpen = !dbgOpen;
    dbgPanel.hidden = !dbgOpen;
    btnDbgToggle.classList.toggle("active", dbgOpen);
  });
  btnLbToggle.addEventListener("click", () => {
    lbCollapsed = !lbCollapsed;
    leaderboardEl.hidden = lbCollapsed;
    setText(btnLbToggle, lbCollapsed ? "Топ ▸" : "Топ ▾");
  });

  btnUpgradeHq.addEventListener("click", actions.onUpgradeHq);
  btnConfirmTp.addEventListener("click", actions.onConfirmTeleport);
  btnCancelTp.addEventListener("click", actions.onCancelTeleport);
  btnCardUpgrade.addEventListener("click", actions.onCardUpgrade);
  btnCardRepair.addEventListener("click", actions.onCardRepair);
  btnCardSell.addEventListener("click", actions.onCardSell);
  btnBarracksPause.addEventListener("click", actions.onToggleBarracksPause);
  for (const btn of droneKindBtns) {
    const kind = Number(btn.dataset.droneKind);
    btn.addEventListener("click", () => actions.onSetBarracksDrone(kind));
  }
  for (const btn of turretModeBtns) {
    const mode = Number(btn.dataset.turretMode);
    btn.addEventListener("click", () => actions.onSetTurretMode(mode));
  }

  btnBase.addEventListener("click", actions.onBase);
  btnDrones.addEventListener("click", actions.onDrones);
  btnAuto.addEventListener("click", actions.onToggleAutoReinforce);
  btnHome.addEventListener("click", actions.onRecallHome);
  btnTp.addEventListener("click", actions.onTeleportAim);
  for (const btn of toolBtns) {
    const code = Number(btn.dataset.tool);
    btn.addEventListener("click", () => actions.onSelectTool(code));
  }
  btnRespawn.addEventListener("click", actions.onRespawn);

  const syncCard = (card: SelectedCardView | null | undefined): void => {
    cardEl.hidden = !card;
    if (!card) {
      return;
    }
    setText(cardTitle, `${card.title} · Ур.${card.level}`);
    setText(cardHpText, `HP ${Math.ceil(card.hp)} / ${Math.ceil(card.max_hp)}`);
    const widthPct = `${Math.round(card.hp_ratio * 100)}%`;
    if (cardHpFill.style.width !== widthPct) {
      cardHpFill.style.width = widthPct;
    }

    cardBarracks.hidden = !card.barracks;
    if (card.barracks) {
      setText(btnBarracksPause, card.barracks.paused ? "Пуск" : "Пауза");
      btnBarracksPause.classList.toggle("active", card.barracks.paused);
      for (const btn of droneKindBtns) {
        const kind = Number(btn.dataset.droneKind);
        btn.classList.toggle("active", card.barracks.drone_kind === kind);
        btn.disabled = card.barracks.level < kind + 1;
      }
    }

    cardTurret.hidden = !card.turret;
    if (card.turret) {
      for (const btn of turretModeBtns) {
        const mode = Number(btn.dataset.turretMode);
        btn.classList.toggle("active", card.turret.mode === mode);
        btn.disabled = card.turret.level < mode + 1;
      }
    }

    btnCardUpgrade.hidden = !card.has_upgrade;
    if (card.has_upgrade) {
      btnCardUpgrade.disabled = !card.can_upgrade;
      setText(btnCardUpgrade, `Ап (${formatCost(card.upgrade_energy, card.upgrade_essence)})`);
    }

    btnCardRepair.disabled = !card.can_repair;
    setText(btnCardRepair, card.is_repairing ? "Чинится" : "Ремонт");

    btnCardSell.hidden = !card.can_sell;
    if (card.can_sell) {
      setText(btnCardSell, `Продать (+${formatCost(card.sell_energy, card.sell_essence)})`);
    }
  };

  return {
    sync(s: UiState): void {
      vignetteEl.classList.toggle("active", s.under_attack);

      const rate = s.energy_rate.toFixed(1);
      setText(
        resourcesEl,
        `Эн: ${Math.floor(s.energy)}/${Math.floor(s.energy_cap)} (+${rate}/с) | Эсс: ${Math.floor(s.essence)} | Др: ${s.supply_used}/${s.supply_cap} | Очки: ${s.score}`,
      );

      btnUpgradeHq.disabled = !s.hq_can_upgrade;
      btnUpgradeHq.classList.toggle("ready", s.hq_can_upgrade);
      setText(
        btnUpgradeHq,
        s.hq_has_upgrade
          ? `Ядро ${s.hq_level} → ${s.hq_level + 1} (${formatCost(s.hq_upgrade_energy, s.hq_upgrade_essence)})`
          : `Ядро ${s.hq_level} (MAX)`,
      );

      if (dbgOpen) {
        const ping = s.rtt_ms >= 0 ? `${s.rtt_ms} мс` : "—";
        const tps = s.server_tps > 0 ? s.server_tps.toFixed(1) : "—";
        setText(
          dbgPanel,
          `Ping: ${ping} | FPS: ${s.fps} | TPS: ${tps} | Тик: ${s.server_tick} | Сущн: ${s.entities_count}`,
        );
      }

      const hasLb = s.leaderboard_text.length > 0;
      lbWrap.hidden = !hasLb;
      if (hasLb) {
        leaderboardEl.hidden = lbCollapsed;
        setText(leaderboardEl, s.leaderboard_text);
      }

      toastEl.hidden = !s.toast_text;
      if (s.toast_text) {
        setText(toastEl, s.toast_text);
      }

      const hasConfirm = s.teleport_confirm_cost !== null && s.teleport_confirm_cost !== undefined;
      confirmBar.hidden = !hasConfirm;
      if (hasConfirm) {
        setText(confirmText, `Прыжок: ${Math.round(s.teleport_confirm_cost!)} Эн.`);
      }

      syncCard(s.selected_card);

      btnBase.classList.toggle("active", !s.context_is_drones);
      btnDrones.classList.toggle("active", s.context_is_drones);
      btnDrones.disabled = !s.drones_enabled;
      setText(btnDrones, s.squad_count > 0 ? `Дроны · ${s.squad_count}` : "Дроны");
      btnAuto.classList.toggle("active", s.auto_reinforce);
      btnHome.disabled = !s.recall_enabled;
      btnTp.classList.toggle("active", s.teleport_aim);
      setText(btnTp, s.teleport_aim && s.teleport_cost > 0 ? `Прыжок (${Math.round(s.teleport_cost)})` : "Прыжок (T)");

      for (const btn of toolBtns) {
        const code = Number(btn.dataset.tool);
        btn.classList.toggle("active", s.active_tool_code === code);
        if (code >= 0 && code < s.build_costs.length) {
          const cost = s.build_costs[code];
          btn.classList.toggle("unaffordable", !cost.can_afford);
          setText(btn, `${BUILD_TOOL_LABELS[code]} (${formatCost(cost.energy, cost.essence)})`);
        }
      }

      gameOverOverlay.hidden = !s.game_over_text;
      if (s.game_over_text) {
        setText(gameOverStats, s.game_over_text);
      }
    },
  };
}

function setText(el: HTMLElement, text: string): void {
  if (el.textContent !== text) {
    el.textContent = text;
  }
}

function formatCost(energy: number, essence: number): string {
  const e = Math.round(energy);
  const s = Math.round(essence);
  if (s > 0 && e > 0) {
    return `${e}Э/${s}С`;
  }
  return s > 0 ? `${s}С` : `${e}Э`;
}
