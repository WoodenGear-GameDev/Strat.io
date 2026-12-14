/**
 * Контекстная карточка выделенного здания (`.panel.building-card`).
 * Опирается на docs/client_and_controls.md §2 и docs/roadmap.md (Этап B.1).
 */
import type { UiState } from "../renderer/types";
import type { HudActions } from "./bridge";
import { formatCost, setText } from "./index";

/** Подключает карточку выделенного здания и её контекстные элементы (Турель/Казарма). */
export function mountSelection(actions: HudActions): (state: UiState) => void {
  const cardEl = document.getElementById("building-card") as HTMLDivElement;
  const cardTitle = document.getElementById("card-title") as HTMLElement;
  const cardLevel = document.getElementById("card-level") as HTMLSpanElement;
  const cardHpText = document.getElementById("card-hp-text") as HTMLSpanElement;
  const cardHpFill = document.getElementById("card-hp-fill") as HTMLDivElement;
  const cardBarracks = document.getElementById("card-barracks") as HTMLDivElement;
  const btnBarracksPause = document.getElementById("btn-barracks-pause") as HTMLButtonElement;
  const droneKindBtns = Array.from(document.querySelectorAll<HTMLButtonElement>("[data-drone-kind]"));
  const cardTurret = document.getElementById("card-turret") as HTMLDivElement;
  const turretModeBtns = Array.from(document.querySelectorAll<HTMLButtonElement>("[data-turret-mode]"));
  const btnCardUpgrade = document.getElementById("btn-card-upgrade") as HTMLButtonElement;
  const btnCardRepair = document.getElementById("btn-card-repair") as HTMLButtonElement;
  const btnCardSell = document.getElementById("btn-card-sell") as HTMLButtonElement;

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

  return (s: UiState): void => {
    const card = s.selected_card;
    cardEl.classList.toggle("hidden", !card);
    if (!card) {
      return;
    }

    setText(cardTitle, card.title);
    setText(cardLevel, `Ур. ${card.level}`);
    setText(cardHpText, `${Math.ceil(card.hp)} / ${Math.ceil(card.max_hp)} HP`);
    const widthPct = `${Math.round(card.hp_ratio * 100)}%`;
    if (cardHpFill.style.width !== widthPct) {
      cardHpFill.style.width = widthPct;
    }
    cardHpFill.classList.toggle("low", card.hp_ratio < 0.4);

    cardBarracks.classList.toggle("hidden", !card.barracks);
    if (card.barracks) {
      setText(btnBarracksPause, card.barracks.paused ? "▶ Пуск" : "⏸ Пауза");
      btnBarracksPause.classList.toggle("active", card.barracks.paused);
      for (const btn of droneKindBtns) {
        const kind = Number(btn.dataset.droneKind);
        btn.classList.toggle("active", card.barracks.drone_kind === kind);
        btn.disabled = card.barracks.level < kind + 1;
      }
    }

    cardTurret.classList.toggle("hidden", !card.turret);
    if (card.turret) {
      for (const btn of turretModeBtns) {
        const mode = Number(btn.dataset.turretMode);
        btn.classList.toggle("active", card.turret.mode === mode);
        btn.disabled = card.turret.level < mode + 1;
      }
    }

    btnCardUpgrade.classList.toggle("hidden", !card.has_upgrade);
    if (card.has_upgrade) {
      btnCardUpgrade.disabled = !card.can_upgrade;
      setText(btnCardUpgrade, `Ап (${formatCost(card.upgrade_energy, card.upgrade_essence)})`);
    }

    btnCardRepair.disabled = !card.can_repair;
    setText(btnCardRepair, card.is_repairing ? "Чинится" : "Ремонт");

    btnCardSell.classList.toggle("hidden", !card.can_sell);
    if (card.can_sell) {
      setText(btnCardSell, `Продать (+${formatCost(card.sell_energy, card.sell_essence)})`);
    }
  };
}
