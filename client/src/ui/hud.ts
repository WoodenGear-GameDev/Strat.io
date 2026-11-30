import { getBuildingConfigByKind, getUnitConfigByKind } from "../game/balance.ts";
import {
  encodeConfigureBuilding,
  encodeRepairBuilding,
  encodeSellBuilding,
  encodeUpgradeBuilding,
  type LeaderboardEntry,
} from "../game/protocol.ts";
import type { ClientGameState } from "../game/state/index.ts";
import type { WsTransport } from "../transport/wsTransport.ts";

export interface HudControlCallbacks {
  selectSquad(squadId: number): void;
  toggleBuild(kind: number): void;
  toggleActionMode(mode: "upgrade" | "repair" | "sell"): void;
  toggleTeleportMode(): void;
  confirmPendingAction(): void;
  toggleReinforce(squadId: number): void;
  recallSquadHome(squadId: number): void;
  selectBuilding(id: number | null): void;
  cancelTeleportMode(): void;
}

const ENERGY_ICO_SVG =
  '<svg class="res-ico" viewBox="0 0 24 24" aria-hidden="true"><path d="M13 2L4.5 13.5H11L10 22l9.5-11.5H13L13 2z" fill="currentColor" /></svg>';
const ESSENCE_ICO_SVG =
  '<svg class="res-ico" viewBox="0 0 24 24" aria-hidden="true"><polygon points="12,3 20,12 12,21 4,12" fill="none" stroke="currentColor" stroke-width="2.2" /></svg>';

function resPairHtml(amount: number | string, icoSvg: string): string {
  return `<span class="res-pair">${icoSvg}<span>${amount}</span></span>`;
}

function el<T extends HTMLElement = HTMLElement>(id: string): T {
  return document.getElementById(id) as T;
}

export class HudController {
  private toastTimer: number | undefined;
  private keys = new Map<string, string>();
  private domCache = new WeakMap<Element, string>();
  private controls: HudControlCallbacks | null = null;
  private squadButtonsInit = false;
  private squadBaseBtn!: HTMLButtonElement;
  private squadDronesBtn!: HTMLButtonElement;
  private squadRfBtn!: HTMLButtonElement;
  private squadHomeBtn!: HTMLButtonElement;

  private buildingCard = el<HTMLDivElement>("building-card");
  private confirmBar = el<HTMLDivElement>("confirm-bar");
  private confirmOkBtn = el<HTMLButtonElement>("confirm-ok-btn");
  private squadBar = el<HTMLDivElement>("squad-bar");
  private btnTeleport = el<HTMLButtonElement>("btn-teleport");
  private toastEl = el<HTMLDivElement>("toast");
  private debugToggleBtn = el<HTMLButtonElement>("debug-toggle-btn");
  private debugPanel = el<HTMLDivElement>("debug-panel");
  private hudLeaderboard = el<HTMLOListElement>("hud-leaderboard");

  constructor(
    private state: ClientGameState,
    private transport: WsTransport,
  ) {}

  private setDom(node: Element, kind: "html" | "text" | "title" | "width", val: string): void {
    const prev = this.domCache.get(node);
    const tagged = `${kind}:${val}`;
    if (prev === tagged) return;
    this.domCache.set(node, tagged);
    if (kind === "html") node.innerHTML = val;
    else if (kind === "text") node.textContent = val;
    else if (kind === "title") (node as HTMLElement).title = val;
    else (node as HTMLElement).style.width = val;
  }

  private changed(slot: string, key: string): boolean {
    if (this.keys.get(slot) === key) return false;
    this.keys.set(slot, key);
    return true;
  }

  private selectedBuildingId(): number | null {
    return this.state.interaction.kind === "building_card" ? this.state.interaction.buildingId : null;
  }

  bindControls(controls: HudControlCallbacks): void {
    this.controls = controls;

    const hudOverlay = el("hud-overlay");
    // A real tap on HUD always emits pointerdown on HUD first; a ghost click synthesized
    // after tapping the canvas skips pointerdown on HUD and arrives shortly after lastTouchTapMs.
    hudOverlay.addEventListener(
      "pointerdown",
      () => {
        this.state.lastTouchTapMs = -10_000;
      },
      true,
    );
    hudOverlay.addEventListener(
      "click",
      (e) => {
        if (performance.now() - this.state.lastTouchTapMs < 400) {
          e.stopPropagation();
          e.preventDefault();
        }
      },
      true,
    );

    this.debugToggleBtn.addEventListener("click", () => {
      const hidden = this.debugPanel.classList.toggle("hidden");
      this.debugToggleBtn.classList.toggle("active", !hidden);
      this.debugToggleBtn.setAttribute("aria-pressed", String(!hidden));
    });

    const lbPanel = el<HTMLDivElement>("lb-panel");
    const lbToggleBtn = el<HTMLButtonElement>("lb-toggle-btn");
    lbToggleBtn.addEventListener("click", () => {
      const collapsed = lbPanel.classList.toggle("collapsed");
      lbToggleBtn.setAttribute("aria-expanded", String(!collapsed));
    });

    el<HTMLButtonElement>("hud-hq-btn").addEventListener("click", () => {
      const hq = this.state.getHqBuilding();
      if (!hq || hq.hp <= 0) return;
      if (this.state.canUpgradeHq()) {
        const effLvl = hq.level + this.state.getPendingUpgradeLevel(hq.id);
        const nextLvl = getBuildingConfigByKind(this.state.balance, 0)?.levels[effLvl];
        if (this.transport.send(encodeUpgradeBuilding(hq.id)) && nextLvl) {
          this.state.attachPendingAction({
            kind: "upgrade",
            buildingId: hq.id,
            energyCost: nextLvl.cost ?? 0,
            trophyCost: nextLvl.trophy_cost ?? 0,
          });
          this.updateToolbarUi();
        }
      } else {
        controls.selectBuilding(hq.id);
      }
    });

    for (const btn of document.querySelectorAll<HTMLButtonElement>(".build-btn")) {
      btn.addEventListener("click", () => controls.toggleBuild(Number(btn.dataset.kind)));
    }

    el("btn-action-upgrade").addEventListener("click", () => controls.toggleActionMode("upgrade"));
    el("btn-action-repair").addEventListener("click", () => controls.toggleActionMode("repair"));
    el("btn-action-sell").addEventListener("click", () => controls.toggleActionMode("sell"));
    this.btnTeleport.addEventListener("click", () => controls.toggleTeleportMode());

    el("bcard-upgrade").addEventListener("click", () => {
      const bid = this.selectedBuildingId();
      const b = bid !== null ? this.state.buildings.get(bid) : undefined;
      if (!b || bid === null) return;
      const effLvl = b.level + this.state.getPendingUpgradeLevel(bid);
      const nextLvl = getBuildingConfigByKind(this.state.balance, b.kind)?.levels[effLvl];
      if (this.transport.send(encodeUpgradeBuilding(bid)) && nextLvl) {
        this.state.attachPendingAction({
          kind: "upgrade",
          buildingId: bid,
          energyCost: nextLvl.cost ?? 0,
          trophyCost: nextLvl.trophy_cost ?? 0,
        });
        this.updateToolbarUi();
      }
    });
    el("bcard-hq-regen").addEventListener("click", () => {
      const bid = this.selectedBuildingId();
      if (bid !== null && this.transport.send(encodeRepairBuilding(bid))) {
        this.state.attachPendingAction({ kind: "repair", buildingId: bid });
        this.updateToolbarUi();
      }
    });
    el("bcard-barracks-pause").addEventListener("click", () => {
      const bid = this.selectedBuildingId();
      const b = bid !== null ? this.state.buildings.get(bid) : undefined;
      if (b && b.kind === 3) {
        const effMeta = this.state.getPendingConfigMeta(b.id) ?? b.meta;
        const nextMeta = effMeta ^ 0x01;
        if (this.transport.send(encodeConfigureBuilding(b.id, nextMeta))) {
          this.state.attachPendingAction({ kind: "configure", buildingId: b.id, meta: nextMeta });
          this.updateToolbarUi();
        }
      }
    });
    for (let idx = 0; idx < 3; idx++) {
      el(`bcard-unit-${idx}`).addEventListener("click", () => {
        const bid = this.selectedBuildingId();
        const b = bid !== null ? this.state.buildings.get(bid) : undefined;
        if (b && b.kind === 3) {
          const effMeta = this.state.getPendingConfigMeta(b.id) ?? b.meta;
          const nextMeta = (effMeta & ~0x1c) | ((idx & 0x07) << 2);
          if (this.transport.send(encodeConfigureBuilding(b.id, nextMeta))) {
            this.state.attachPendingAction({ kind: "configure", buildingId: b.id, meta: nextMeta });
            this.updateToolbarUi();
          }
        }
      });
      el(`bcard-tmode-${idx}`).addEventListener("click", () => {
        const bid = this.selectedBuildingId();
        const b = bid !== null ? this.state.buildings.get(bid) : undefined;
        if (!b || b.kind !== 2) return;
        const effLvl = b.level + this.state.getPendingUpgradeLevel(b.id);
        const effMeta = this.state.getPendingConfigMeta(b.id) ?? b.meta;
        if (idx < effLvl && (effMeta & 0x03) !== idx) {
          if (this.transport.send(encodeConfigureBuilding(b.id, idx))) {
            this.state.attachPendingAction({ kind: "configure", buildingId: b.id, meta: idx });
            this.updateToolbarUi();
          }
        }
      });
    }
    el("bcard-sell").addEventListener("click", () => {
      const bid = this.selectedBuildingId();
      if (bid === null) return;
      this.state.markBuildingPendingSold(bid);
      if (this.transport.send(encodeSellBuilding(bid))) {
        this.state.attachPendingAction({ kind: "sell", buildingId: bid });
      }
      controls.selectBuilding(null);
    });
    el("bcard-close").addEventListener("click", () => controls.selectBuilding(null));

    this.confirmOkBtn.addEventListener("click", () => controls.confirmPendingAction());
    el("confirm-cancel-btn").addEventListener("click", () => controls.cancelTeleportMode());
  }

  showToast(text: string, durationMs = 2300): void {
    this.toastEl.textContent = text;
    this.toastEl.classList.remove("hidden");
    window.clearTimeout(this.toastTimer);
    this.toastTimer = window.setTimeout(() => this.toastEl.classList.add("hidden"), durationMs);
  }

  updateHqStatusUi(): void {
    const hqLevel = this.state.getHqLevel();
    if (this.changed("hqLvl", String(hqLevel))) {
      el("hud-hq-level").textContent = String(hqLevel);
    }
    const ready = this.state.canUpgradeHq();
    if (this.changed("hqReady", ready ? "1" : "0")) {
      el("hud-hq-btn").classList.toggle("hq-ready", ready);
    }
  }

  updateToolbarUi(): void {
    const hqLevel = this.state.getHqLevel();
    this.renderDock(hqLevel);
    this.renderTeleportUi();
    this.renderSquadBar();
    this.renderBuildingCard(hqLevel);
  }

  private renderDock(hqLevel: number): void {
    const activeBuild =
      this.state.interaction.kind === "build" ? this.state.interaction.buildKind : null;
    const activeAction =
      this.state.interaction.kind === "action" ? this.state.interaction.action : null;

    for (const btn of document.querySelectorAll<HTMLButtonElement>(".build-btn")) {
      const kind = Number(btn.dataset.kind);
      const locked = kind === 5 && hqLevel < 3;
      btn.disabled = locked;
      btn.classList.toggle("active", !locked && activeBuild === kind);
      const cfg = getBuildingConfigByKind(this.state.balance, kind);
      const c = cfg?.levels[0]?.cost ?? 0;
      const tc = this.state.dynamicBuildTrophyCost(kind);
      const costEl = document.getElementById(`cost-${kind}`);
      if (costEl) {
        const html = locked
          ? "Ядро 3"
          : c > 0 && tc > 0
            ? `${resPairHtml(c, ENERGY_ICO_SVG)}${resPairHtml(tc, ESSENCE_ICO_SVG)}`
            : tc > 0
              ? resPairHtml(tc, ESSENCE_ICO_SVG)
              : c > 0
                ? resPairHtml(c, ENERGY_ICO_SVG)
                : "—";
        this.setDom(costEl, "html", html);
      }
      const hk = kind === 5 ? 4 : kind === 6 ? 5 : kind;
      this.setDom(
        btn,
        "title",
        locked
          ? "Узел [4] (нужно Ядро Ур. 3)"
          : tc > 0
            ? `${cfg?.name ?? "Здание"} [${hk}] (${c} энергии + ${tc} эссенции)`
            : `${cfg?.name ?? "Здание"} [${hk}] (${c} энергии)`,
      );
      btn.classList.toggle(
        "cant-afford",
        !locked && ((c > 0 && this.state.energy < c) || (tc > 0 && this.state.trophies < tc)),
      );
    }

    el("btn-action-upgrade").classList.toggle("active", activeAction === "upgrade");
    el("btn-action-repair").classList.toggle("active", activeAction === "repair");
    el("btn-action-sell").classList.toggle("active", activeAction === "sell");
  }

  private renderTeleportUi(): void {
    const ownTp =
      this.state.playerId !== null
        ? this.state.teleports.find((t) => t.ownerId === this.state.playerId)
        : undefined;
    const pendingTp = !ownTp ? this.state.getPendingTeleport() : null;
    const isCharging = Boolean(ownTp || pendingTp);
    const cdSec = Math.max(0, Math.ceil(this.state.teleportCdSec));
    const onCd = !isCharging && cdSec > 0;
    this.btnTeleport.classList.toggle("active", this.state.interaction.kind === "teleport" || isCharging);
    this.btnTeleport.disabled = isCharging || onCd;
    const chargeSec = Math.max(0.2, this.state.balance.world.teleport_charge_sec ?? 1.05);
    const pendingPct = pendingTp
      ? Math.min(99, Math.round(((performance.now() - pendingTp.sentAt) / (chargeSec * 1000)) * 100))
      : 0;
    this.setDom(
      el("teleport-label"),
      "text",
      ownTp
        ? `Заряд ${Math.round((ownTp.progressU8 / 255) * 100)}%`
        : pendingTp
          ? `Заряд ${pendingPct}%`
          : onCd
            ? `КД ${cdSec}с`
            : "Гиперпрыжок",
    );

    if (this.state.interaction.kind === "teleport" && this.state.interaction.pendingTarget) {
      const tp = this.state.interaction.pendingTarget;
      const check = this.state.validateTeleportTarget(tp.x, tp.y);
      this.confirmOkBtn.disabled = !check.valid;
      this.setDom(el("confirm-ok-label"), "html", `Гиперпрыжок (${resPairHtml(check.cost, ENERGY_ICO_SVG)})`);
      this.confirmBar.classList.remove("hidden");
    } else {
      this.confirmOkBtn.disabled = false;
      this.confirmBar.classList.add("hidden");
    }
  }

  private renderBuildingCard(hqLevel: number): void {
    const bid = this.selectedBuildingId();
    const b = bid !== null ? this.state.buildings.get(bid) : undefined;
    if (!b) {
      this.buildingCard.classList.add("hidden");
      return;
    }

    const effLevel = Math.min(3, b.level + this.state.getPendingUpgradeLevel(b.id));
    const effMeta = this.state.getPendingConfigMeta(b.id) ?? b.meta;
    const hq = this.state.getHqBuilding();
    const effHqLevel = Math.min(3, hqLevel + (hq ? this.state.getPendingUpgradeLevel(hq.id) : 0));

    const cfg = getBuildingConfigByKind(this.state.balance, b.kind);
    this.setDom(el("bcard-name"), "text", cfg?.name ?? "Здание");
    this.setDom(el("bcard-level"), "text", `Ур. ${effLevel}`);

    const hpRatio = Math.max(0, Math.min(1, b.hp / Math.max(1, b.maxHp)));
    const hpFill = el("bcard-hp-fill");
    this.setDom(hpFill, "width", `${(hpRatio * 100).toFixed(1)}%`);
    hpFill.classList.toggle("low", hpRatio < 0.4);
    this.setDom(el("bcard-hp-text"), "text", `${Math.ceil(b.hp)} / ${Math.ceil(b.maxHp)} HP`);

    const missingHp = Math.max(0, Math.ceil(b.maxHp - b.hp));
    const isRepairing = b.repairDs > 0 || this.state.hasPendingRepair(b.id);
    const showRepair = missingHp > 0 || isRepairing;
    el("bcard-hq").classList.toggle("hidden", !showRepair);
    if (showRepair) {
      const regenBtn = el<HTMLButtonElement>("bcard-hq-regen");
      if (isRepairing) {
        regenBtn.classList.add("active");
        regenBtn.disabled = true;
        this.setDom(regenBtn, "html", b.repairDs > 0 ? `Ремонт... ${(b.repairDs * 0.1).toFixed(1)}с` : "Ремонт...");
      } else {
        const perHp = this.state.balance.world.repair_energy_per_hp ?? 0.35;
        const fullDur = Math.max(0.6, this.state.balance.world.repair_full_duration_sec ?? 10.0);
        const affordHp = Math.floor(Math.max(0, this.state.getEffectiveEnergy()) / Math.max(0.01, perHp));
        const healHp = Math.min(missingHp, affordHp > 0 ? affordHp : missingHp);
        const durSec = Math.max(0.6, Math.min(fullDur, (healHp / Math.max(1, b.maxHp)) * fullDur));
        regenBtn.classList.remove("active");
        regenBtn.disabled = this.state.getEffectiveEnergy() < perHp;
        this.setDom(
          regenBtn,
          "html",
          `<span class="btn-label">Ремонт (+${healHp} HP · ${resPairHtml(Math.ceil(healHp * perHp), ENERGY_ICO_SVG)} · ${durSec.toFixed(1)}с)</span>`,
        );
      }
    }

    const showBarracks = b.kind === 3;
    el("bcard-barracks").classList.toggle("hidden", !showBarracks);
    if (showBarracks) {
      const paused = (effMeta & 0x01) !== 0;
      const unitType = (effMeta >> 2) & 0x07;
      const pauseBtn = el<HTMLButtonElement>("bcard-barracks-pause");
      pauseBtn.textContent = paused ? "▶ Пуск" : "⏸ Пауза";
      pauseBtn.classList.toggle("paused", paused);
      for (let idx = 0; idx < 3; idx++) {
        const btn = el<HTMLButtonElement>(`bcard-unit-${idx}`);
        const uCfg = getUnitConfigByKind(this.state.balance, idx);
        if (uCfg) {
          const sup = uCfg.supply_cost ?? (idx === 2 ? 3 : idx === 1 ? 2 : 1);
          const uCost = Math.round(uCfg.cost ?? 0);
          const costStr = uCost > 0 ? ` ${resPairHtml(uCost, ENERGY_ICO_SVG)}` : "";
          this.setDom(
            btn,
            "html",
            `<span class="btn-label">${sup > 1 ? `${uCfg.name}${costStr} [${sup}]` : `${uCfg.name}${costStr}`}</span>`,
          );
        }
        btn.classList.toggle("active", unitType === idx);
        btn.disabled = (idx === 1 && effLevel < 2) || (idx === 2 && effLevel < 3);
      }
    }

    const showTurret = b.kind === 2;
    el("bcard-turret").classList.toggle("hidden", !showTurret);
    if (showTurret) {
      const tMode = effMeta & 0x03;
      const modeNames = ["Автопушка", "Плазма", "Осадная"];
      for (let idx = 0; idx < 3; idx++) {
        const btn = el<HTMLButtonElement>(`bcard-tmode-${idx}`);
        const locked = idx >= effLevel;
        const isCurrent = tMode === idx;
        const label = locked
          ? `${modeNames[idx]} (Ур.${idx + 1})`
          : isCurrent && b.reconfigDs > 0
            ? `${modeNames[idx]} (${(b.reconfigDs / 10).toFixed(1)}с)`
            : modeNames[idx];
        this.setDom(btn, "text", label);
        btn.classList.toggle("active", isCurrent);
        btn.disabled = locked;
      }
    }

    const upgradeBtn = el<HTMLButtonElement>("bcard-upgrade");
    const upgradeLbl = el("bcard-upgrade-label");
    const nextLvl = cfg?.levels[effLevel];
    const tierBlocked = b.kind !== 0 && effLevel >= Math.min(3, effHqLevel + 1);
    if (!nextLvl) {
      upgradeBtn.disabled = true;
      this.setDom(upgradeLbl, "html", "Макс. ур.");
    } else if (tierBlocked) {
      upgradeBtn.disabled = true;
      this.setDom(upgradeLbl, "html", `Нужно Ядро Ур.${effLevel}`);
    } else {
      const tCost = nextLvl.trophy_cost ?? 0;
      const eCost = nextLvl.cost ?? 0;
      upgradeBtn.disabled =
        this.state.getEffectiveEnergy() < eCost || this.state.getEffectiveTrophies() < tCost;
      const costHtml =
        tCost > 0 && eCost <= 0
          ? resPairHtml(tCost, ESSENCE_ICO_SVG)
          : tCost > 0
            ? `${resPairHtml(eCost, ENERGY_ICO_SVG)} ${resPairHtml(tCost, ESSENCE_ICO_SVG)}`
            : resPairHtml(eCost, ENERGY_ICO_SVG);
      this.setDom(upgradeLbl, "html", `Улучшить (${costHtml})`);
    }

    const sellBtn = el<HTMLButtonElement>("bcard-sell");
    sellBtn.classList.toggle("hidden", b.kind === 0);
    if (b.kind !== 0) {
      const eRef = this.state.computeSellRefund(b);
      const tRef = this.state.computeSellTrophyRefund(b);
      this.setDom(
        el("bcard-sell-label"),
        "html",
        tRef > 0
          ? `Продать (${resPairHtml(`+${eRef}`, ENERGY_ICO_SVG)} ${resPairHtml(`+${tRef}`, ESSENCE_ICO_SVG)})`
          : `Продать (${resPairHtml(`+${eRef}`, ENERGY_ICO_SVG)})`,
      );
    }

    this.buildingCard.classList.remove("hidden");
  }

  private ensureSquadButtons(): void {
    if (this.squadButtonsInit) return;
    this.squadButtonsInit = true;
    const mk = (cls: string, text: string, title: string, onClick: () => void): HTMLButtonElement => {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = cls;
      btn.textContent = text;
      btn.title = title;
      btn.addEventListener("pointerdown", (e) => e.stopPropagation());
      btn.addEventListener("click", (e) => {
        e.stopPropagation();
        btn.blur();
        onClick();
      });
      this.squadBar.appendChild(btn);
      return btn;
    };
    this.squadBaseBtn = mk("squad-pill", "База", "Переключиться на Базу [~ / Q / Tab]", () =>
      this.controls?.selectSquad(0),
    );
    this.squadDronesBtn = mk("squad-pill combat", "Дроны · 0", "Переключиться на Дронов [E / Tab]", () =>
      this.controls?.selectSquad(1),
    );
    this.squadRfBtn = mk(
      "squad-pill combat",
      "↻ Подкреп",
      "Новые дроны из казарм автоматически летят в отряд",
      () => this.controls?.toggleReinforce(1),
    );
    this.squadHomeBtn = mk("squad-pill", "⌂ Домой", "Вернуть дронов на базу в режим патруля", () =>
      this.controls?.recallSquadHome(1),
    );
  }

  renderSquadBar(): void {
    if (this.state.playerId === null || !this.state.hasDroneForces()) {
      if (this.changed("squadBar", "none")) this.squadBar.classList.add("hidden");
      return;
    }
    this.ensureSquadButtons();
    let totalDrones = 0;
    let hasCombatDrones = false;
    for (const u of this.state.units.values()) {
      if (u.ownerId !== this.state.playerId) continue;
      totalDrones++;
      if (u.squad === 1) hasCombatDrones = true;
    }
    const isDrones = this.state.focus === "drones";
    const rfOn = this.state.reinforceSquad > 0;
    const canRecall = hasCombatDrones || this.state.droneOrder !== null;
    if (!this.changed("squadBar", `${isDrones ? 1 : 0}:${rfOn ? 1 : 0}:${canRecall ? 1 : 0}:${totalDrones}`)) {
      return;
    }

    this.squadBar.classList.remove("hidden");
    this.squadBaseBtn.classList.toggle("active", !isDrones);
    this.squadDronesBtn.classList.toggle("active", isDrones);
    this.setDom(this.squadDronesBtn, "text", `Дроны · ${totalDrones}`);
    this.squadRfBtn.classList.remove("hidden");
    this.squadRfBtn.classList.toggle("active", rfOn);
    this.squadHomeBtn.classList.remove("hidden");
    this.squadHomeBtn.disabled = !canRecall;
  }

  sync(): void {
    this.updateHqStatusUi();
    this.updateToolbarUi();
  }

  updateMatchLeaderboard(entries: LeaderboardEntry[]): void {
    const top = entries.slice(0, 5);
    const key = top
      .map((e) => `${e.playerId}:${e.score}:${this.state.playerNames.get(e.playerId) ?? e.playerId}`)
      .join("|");
    if (!this.changed("lb", `${this.state.playerId ?? ""}|${key}`)) return;

    this.hudLeaderboard.innerHTML = "";
    top.forEach((entry, idx) => {
      const li = document.createElement("li");
      li.className = entry.playerId === this.state.playerId ? "lb-item is-self" : "lb-item";
      const left = document.createElement("span");
      left.className = "lb-left";
      const rank = document.createElement("span");
      rank.className = "lb-rank";
      rank.textContent = String(idx + 1);
      const nameEl = document.createElement("span");
      nameEl.className = "lb-name";
      nameEl.textContent = this.state.playerNames.get(entry.playerId) ?? `#${entry.playerId}`;
      const scoreEl = document.createElement("span");
      scoreEl.className = "lb-score";
      scoreEl.textContent = String(entry.score);
      left.append(rank, nameEl);
      li.append(left, scoreEl);
      this.hudLeaderboard.appendChild(li);
    });
  }

  updateSnapshotStats(): void {
    let income = 0;
    if (this.state.playerId !== null) {
      for (const b of this.state.buildings.values()) {
        if (b.ownerId !== this.state.playerId || b.hp <= 0) continue;
        income += getBuildingConfigByKind(this.state.balance, b.kind)?.levels[b.level - 1]?.income_per_sec ?? 0;
      }
    }
    this.setDom(el("hud-energy"), "text", `${Math.floor(this.state.energy)} / ${Math.floor(this.state.getEnergyCap())}`);
    this.setDom(el("hud-energy-rate"), "text", `+${Math.round(income)}/с`);
    this.setDom(el("hud-trophies"), "text", `${Math.floor(this.state.trophies)}`);
    this.updateHqStatusUi();

    this.setDom(el("hud-units"), "text", `${this.state.unitCount} / ${this.state.unitCap}`);
    this.setDom(el("hud-tick"), "text", this.state.tick.toString());
    this.setDom(
      el("hud-entities"),
      "text",
      String(this.state.buildings.size + this.state.units.size + this.state.projectiles.size),
    );
    this.updateToolbarUi();
  }

  setFps(fps: number): void {
    this.setDom(el("hud-fps"), "text", fps.toString());
  }

  setTps(tps: number): void {
    this.setDom(el("hud-tps"), "text", String(tps));
  }

  setPing(pingMs: number): void {
    this.setDom(el("hud-ping"), "text", pingMs.toString());
  }

  setCmdAck(cmdAckMs: number): void {
    this.setDom(el("hud-cmd-ack"), "text", cmdAckMs.toString());
  }

  resetUiState(): void {
    if (this.toastTimer !== undefined) {
      window.clearTimeout(this.toastTimer);
      this.toastTimer = undefined;
    }
    this.toastEl.classList.add("hidden");
    this.debugPanel.classList.add("hidden");
    this.debugToggleBtn.classList.remove("active");
    this.debugToggleBtn.setAttribute("aria-pressed", "false");
    this.buildingCard.classList.add("hidden");
    this.confirmBar.classList.add("hidden");
    this.squadBar.classList.add("hidden");
    this.btnTeleport.disabled = false;
    this.setCmdAck(0);
    this.keys.clear();
    this.setDom(this.hudLeaderboard, "html", "");
  }

  setGameOverStats(score: number, survivalSec: number, kills: number, buildingsDestroyed: number): void {
    el("go-score").textContent = score.toString();
    el("go-time").textContent = `${survivalSec} с`;
    el("go-kills").textContent = kills.toString();
    el("go-buildings").textContent = buildingsDestroyed.toString();
  }
}
