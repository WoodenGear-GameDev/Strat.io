import { getBuildingConfigByKind, getUnitConfigByKind } from "../game/balance.ts";
import {
  encodeConfigureBuilding,
  encodeRepairBuilding,
  encodeSellBuilding,
  encodeUpgradeBuilding,
  type LeaderboardEntry,
} from "../game/protocol.ts";
import type { ClientGameState } from "../game/state.ts";
import type { Transport } from "../transport/transport.ts";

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

export class HudController {
  private hudEnergy = document.getElementById("hud-energy") as HTMLElement;
  private hudEnergyRate = document.getElementById("hud-energy-rate") as HTMLElement;
  private hudTrophies = document.getElementById("hud-trophies") as HTMLElement;
  private trophyChip = document.querySelector(".trophy-chip") as HTMLElement | null;
  private hudHqBtn = document.getElementById("hud-hq-btn") as HTMLButtonElement;
  private hudHqLevel = document.getElementById("hud-hq-level") as HTMLElement;
  private hudIntegrityBtn = document.getElementById("hud-base-integrity") as HTMLButtonElement | null;
  private hudIntegrityFill = document.getElementById("hud-integrity-fill") as HTMLElement | null;
  private hudIntegrityPct = document.getElementById("hud-integrity-pct") as HTMLElement | null;
  private hudUnits = document.getElementById("hud-units") as HTMLElement;
  private hudLeaderboard = document.getElementById("hud-leaderboard") as HTMLOListElement;
  private debugToggleBtn = document.getElementById("debug-toggle-btn") as HTMLButtonElement;
  private debugPanel = document.getElementById("debug-panel") as HTMLDivElement;
  private hudTick = document.getElementById("hud-tick") as HTMLElement;
  private hudFps = document.getElementById("hud-fps") as HTMLElement;
  private hudTps = document.getElementById("hud-tps") as HTMLElement;
  private hudPing = document.getElementById("hud-ping") as HTMLElement;
  private hudEntities = document.getElementById("hud-entities") as HTMLElement;

  private buildingCard = document.getElementById("building-card") as HTMLDivElement;
  private bcardName = document.getElementById("bcard-name") as HTMLElement;
  private bcardLevel = document.getElementById("bcard-level") as HTMLElement;
  private bcardHpFill = document.getElementById("bcard-hp-fill") as HTMLDivElement;
  private bcardHpText = document.getElementById("bcard-hp-text") as HTMLElement;
  private bcardHq = document.getElementById("bcard-hq") as HTMLDivElement;
  private bcardHqRegen = document.getElementById("bcard-hq-regen") as HTMLButtonElement;
  private bcardBarracks = document.getElementById("bcard-barracks") as HTMLDivElement;
  private bcardBarracksPause = document.getElementById("bcard-barracks-pause") as HTMLButtonElement;
  private bcardUnitBtns = [
    document.getElementById("bcard-unit-0") as HTMLButtonElement,
    document.getElementById("bcard-unit-1") as HTMLButtonElement,
    document.getElementById("bcard-unit-2") as HTMLButtonElement,
  ];
  private bcardUpgrade = document.getElementById("bcard-upgrade") as HTMLButtonElement;
  private bcardUpgradeLabel = document.getElementById("bcard-upgrade-label") as HTMLElement;
  private bcardSell = document.getElementById("bcard-sell") as HTMLButtonElement;
  private bcardSellLabel = document.getElementById("bcard-sell-label") as HTMLElement;
  private bcardClose = document.getElementById("bcard-close") as HTMLButtonElement;

  private confirmBar = document.getElementById("confirm-bar") as HTMLDivElement;
  private confirmOkBtn = document.getElementById("confirm-ok-btn") as HTMLButtonElement;
  private confirmOkLabel = document.getElementById("confirm-ok-label") as HTMLElement;
  private confirmCancelBtn = document.getElementById("confirm-cancel-btn") as HTMLButtonElement;

  private btnActionUpgrade = document.getElementById("btn-action-upgrade") as HTMLButtonElement;
  private btnActionRepair = document.getElementById("btn-action-repair") as HTMLButtonElement;
  private btnActionSell = document.getElementById("btn-action-sell") as HTMLButtonElement;
  private squadBar = document.getElementById("squad-bar") as HTMLDivElement;
  private btnTeleport = document.getElementById("btn-teleport") as HTMLButtonElement;
  private teleportLabel = document.getElementById("teleport-label") as HTMLElement;
  private toastEl = document.getElementById("toast") as HTMLDivElement;

  private goScore = document.getElementById("go-score") as HTMLElement;
  private goTime = document.getElementById("go-time") as HTMLElement;
  private goKills = document.getElementById("go-kills") as HTMLElement;
  private goBuildings = document.getElementById("go-buildings") as HTMLElement;

  private toastTimer: number | undefined;
  private lastSquadBarKey = "";
  private lastLeaderboardKey = "";
  private lastIntegrityKey = "";
  private lastHqLevelText = "";
  private lastHqReady: boolean | null = null;
  private htmlCache = new WeakMap<HTMLElement, string>();
  private textCache = new WeakMap<HTMLElement, string>();
  private titleCache = new WeakMap<HTMLElement, string>();
  private widthCache = new WeakMap<HTMLElement, string>();
  private controls: HudControlCallbacks | null = null;
  private squadButtonsInit = false;
  private squadBaseBtn!: HTMLButtonElement;
  private squadDronesBtn!: HTMLButtonElement;
  private squadRfBtn!: HTMLButtonElement;
  private squadHomeBtn!: HTMLButtonElement;

  private setHtml(el: HTMLElement, html: string): void {
    if (this.htmlCache.get(el) === html) return;
    this.htmlCache.set(el, html);
    el.innerHTML = html;
  }

  private setText(el: HTMLElement, text: string): void {
    if (this.textCache.get(el) === text) return;
    this.textCache.set(el, text);
    el.textContent = text;
  }

  private setTitle(el: HTMLElement, title: string): void {
    if (this.titleCache.get(el) === title) return;
    this.titleCache.set(el, title);
    el.title = title;
  }

  private setWidth(el: HTMLElement, width: string): void {
    if (this.widthCache.get(el) === width) return;
    this.widthCache.set(el, width);
    el.style.width = width;
  }

  constructor(
    private state: ClientGameState,
    private transport: Transport,
  ) {}

  bindControls(controls: HudControlCallbacks): void {
    this.controls = controls;

    this.debugToggleBtn.addEventListener("click", () => {
      const isHidden = this.debugPanel.classList.toggle("hidden");
      this.debugToggleBtn.classList.toggle("active", !isHidden);
      this.debugToggleBtn.setAttribute("aria-pressed", String(!isHidden));
    });

    this.hudHqBtn.addEventListener("click", () => {
      const hqs = this.state.collectBuildingsByKind(0);
      if (hqs.length === 0) return;
      const hq = hqs[0];
      if (this.state.canUpgradeHq()) {
        this.transport.send(encodeUpgradeBuilding(hq.id));
      } else {
        controls.selectBuilding(hq.id);
      }
    });

    this.hudIntegrityBtn?.addEventListener("click", () => {
      controls.selectSquad(0);
    });

    for (const btn of document.querySelectorAll<HTMLButtonElement>(".build-btn")) {
      btn.addEventListener("click", () => {
        controls.toggleBuild(Number(btn.dataset.kind));
      });
    }

    this.btnActionUpgrade.addEventListener("click", () => controls.toggleActionMode("upgrade"));
    this.btnActionRepair.addEventListener("click", () => controls.toggleActionMode("repair"));
    this.btnActionSell.addEventListener("click", () => controls.toggleActionMode("sell"));
    this.btnTeleport.addEventListener("click", () => controls.toggleTeleportMode());

    this.bcardUpgrade.addEventListener("click", () => {
      if (this.state.selectedBuildingId !== null) {
        this.transport.send(encodeUpgradeBuilding(this.state.selectedBuildingId));
      }
    });

    this.bcardHqRegen.addEventListener("click", () => {
      if (this.state.selectedBuildingId !== null) {
        this.transport.send(encodeRepairBuilding(this.state.selectedBuildingId));
      }
    });

    this.bcardBarracksPause.addEventListener("click", () => {
      if (this.state.selectedBuildingId === null) return;
      const b = this.state.buildings.get(this.state.selectedBuildingId);
      if (!b || b.kind !== 3) return;
      this.transport.send(encodeConfigureBuilding(b.id, b.meta ^ 0x01));
    });

    this.bcardUnitBtns.forEach((btn, idx) => {
      btn.addEventListener("click", () => {
        if (this.state.selectedBuildingId === null) return;
        const b = this.state.buildings.get(this.state.selectedBuildingId);
        if (!b || b.kind !== 3) return;
        const newMeta = (b.meta & ~0x1c) | ((idx & 0x07) << 2);
        this.transport.send(encodeConfigureBuilding(b.id, newMeta));
      });
    });

    this.bcardSell.addEventListener("click", () => {
      if (this.state.selectedBuildingId !== null) {
        const bid = this.state.selectedBuildingId;
        this.state.markBuildingPendingSold(bid);
        this.transport.send(encodeSellBuilding(bid));
        controls.selectBuilding(null);
      }
    });

    this.bcardClose.addEventListener("click", () => {
      controls.selectBuilding(null);
    });

    this.confirmOkBtn.addEventListener("click", () => controls.confirmPendingAction());
    this.confirmCancelBtn.addEventListener("click", () => {
      controls.cancelTeleportMode();
    });
  }

  showToast(text: string, durationMs = 2300): void {
    this.toastEl.textContent = text;
    this.toastEl.classList.remove("hidden");
    window.clearTimeout(this.toastTimer);
    this.toastTimer = window.setTimeout(() => this.toastEl.classList.add("hidden"), durationMs);
  }

  updateHqStatusUi(): void {
    const hqLevel = this.state.getHqLevel();
    const lvlStr = String(hqLevel);
    if (this.lastHqLevelText !== lvlStr) {
      this.lastHqLevelText = lvlStr;
      this.hudHqLevel.textContent = lvlStr;
    }
    const ready = this.state.canUpgradeHq();
    if (this.lastHqReady !== ready) {
      this.lastHqReady = ready;
      this.hudHqBtn.classList.toggle("hq-ready", ready);
    }
  }

  private getEffectiveBuildCost(kind: number): number {
    const cfg = getBuildingConfigByKind(this.state.balance, kind);
    if (!cfg) return 0;
    return cfg.levels[0]?.cost ?? 0;
  }

  updateToolbarUi(): void {
    const hqLevel = this.state.getHqLevel();
    const buildBtns = document.querySelectorAll<HTMLButtonElement>(".build-btn");
    for (const btn of buildBtns) {
      const kind = Number(btn.dataset.kind);
      const beaconLocked = kind === 5 && hqLevel < 3;
      btn.disabled = beaconLocked;
      btn.classList.toggle("active", !beaconLocked && this.state.buildKind === kind);
      const c = this.getEffectiveBuildCost(kind);
      const tc = this.state.dynamicBuildTrophyCost(kind);
      const costEl = document.getElementById(`cost-${kind}`);
      if (costEl) {
        if (beaconLocked) {
          this.setHtml(costEl, "Ядро 3");
        } else if (c > 0 && tc > 0) {
          this.setHtml(costEl, `${resPairHtml(c, ENERGY_ICO_SVG)}${resPairHtml(tc, ESSENCE_ICO_SVG)}`);
        } else if (tc > 0) {
          this.setHtml(costEl, resPairHtml(tc, ESSENCE_ICO_SVG));
        } else if (c > 0) {
          this.setHtml(costEl, resPairHtml(c, ENERGY_ICO_SVG));
        } else {
          this.setHtml(costEl, "—");
        }
      }
      const hk = kind === 5 ? 4 : kind === 6 ? 5 : kind;
      this.setTitle(
        btn,
        beaconLocked
          ? "Узел [4] (нужно Ядро Ур. 3)"
          : tc > 0
            ? `${getBuildingConfigByKind(this.state.balance, kind)?.name ?? "Здание"} [${hk}] (${c} энергии + ${tc} эссенции)`
            : `${getBuildingConfigByKind(this.state.balance, kind)?.name ?? "Здание"} [${hk}] (${c} энергии)`,
      );
      btn.classList.toggle(
        "cant-afford",
        !beaconLocked &&
          ((c > 0 && this.state.energy < c) || (tc > 0 && this.state.trophies < tc)),
      );
    }

    this.btnActionUpgrade.classList.toggle("active", this.state.actionMode === "upgrade");
    this.btnActionRepair.classList.toggle("active", this.state.actionMode === "repair");
    this.btnActionSell.classList.toggle("active", this.state.actionMode === "sell");
    const ownTp =
      this.state.playerId !== null
        ? this.state.teleports.find((t) => t.ownerId === this.state.playerId)
        : undefined;
    const cdSec = Math.max(0, Math.ceil(this.state.teleportCdSec));
    const onCooldown = !ownTp && cdSec > 0;
    this.btnTeleport.classList.toggle("active", this.state.teleportSelectMode || Boolean(ownTp));
    this.btnTeleport.disabled = Boolean(ownTp) || onCooldown;
    this.setText(
      this.teleportLabel,
      ownTp
        ? `Заряд ${Math.round((ownTp.progressU8 / 255) * 100)}%`
        : onCooldown
          ? `КД ${cdSec}с`
          : "Гиперпрыжок",
    );

    this.renderSquadBar();

    if (this.state.pendingTeleport && this.state.teleportSelectMode) {
      const cost = this.state.computeTeleportCost(
        this.state.pendingTeleport.x,
        this.state.pendingTeleport.y,
      );
      this.confirmOkBtn.disabled = this.state.energy < cost;
      this.setHtml(this.confirmOkLabel, `Гиперпрыжок (${resPairHtml(cost, ENERGY_ICO_SVG)})`);
      this.confirmBar.classList.remove("hidden");
    } else {
      this.confirmOkBtn.disabled = false;
      this.confirmBar.classList.add("hidden");
    }

    if (this.state.selectedBuildingId !== null) {
      const b = this.state.buildings.get(this.state.selectedBuildingId);
      if (b) {
        const cfg = getBuildingConfigByKind(this.state.balance, b.kind);
        this.setText(this.bcardName, cfg?.name ?? "Здание");
        this.setText(this.bcardLevel, `Ур. ${b.level}`);

        const hpRatio = Math.max(0, Math.min(1, b.hp / Math.max(1, b.maxHp)));
        this.setWidth(this.bcardHpFill, `${(hpRatio * 100).toFixed(1)}%`);
        this.bcardHpFill.classList.toggle("low", hpRatio < 0.4);
        this.setText(this.bcardHpText, `${Math.ceil(b.hp)} / ${Math.ceil(b.maxHp)} HP`);

        const nextLvl = cfg?.levels[b.level];
        const maxAllowedLvl = Math.min(3, hqLevel + 1);
        const tierBlocked = b.kind !== 0 && b.level >= maxAllowedLvl;
        const missingHp = Math.max(0, Math.ceil(b.maxHp - b.hp));
        const isRepairing = b.repairDs > 0;
        const showRepair = missingHp > 0 || isRepairing;
        const showBarracks = b.kind === 3;

        this.bcardHq.classList.toggle("hidden", !showRepair);
        this.bcardBarracks.classList.toggle("hidden", !showBarracks);
        this.bcardUpgrade.classList.remove("hidden");

        if (showRepair) {
          if (isRepairing) {
            const remSec = b.repairDs * 0.1;
            this.bcardHqRegen.classList.add("active");
            this.bcardHqRegen.disabled = true;
            this.setHtml(this.bcardHqRegen, `Ремонт... ${remSec.toFixed(1)}с`);
          } else {
            const perHp = this.state.balance.world.repair_energy_per_hp ?? 0.35;
            const fullDur = Math.max(
              0.6,
              this.state.balance.world.repair_full_duration_sec ?? 10.0,
            );
            const affordableHp = Math.floor(
              Math.max(0, this.state.energy) / Math.max(0.01, perHp),
            );
            const healHp = Math.min(missingHp, affordableHp > 0 ? affordableHp : missingHp);
            const repairCost = Math.ceil(healHp * perHp);
            const durSec = Math.max(
              0.6,
              Math.min(fullDur, (healHp / Math.max(1, b.maxHp)) * fullDur),
            );
            this.bcardHqRegen.classList.remove("active");
            this.bcardHqRegen.disabled = this.state.energy < perHp;
            this.setHtml(
              this.bcardHqRegen,
              `<span class="btn-label">Ремонт (+${healHp} HP · ${resPairHtml(repairCost, ENERGY_ICO_SVG)} · ${durSec.toFixed(1)}с)</span>`,
            );
          }
        }

        if (showBarracks) {
          const isPaused = (b.meta & 0x01) !== 0;
          const unitType = (b.meta >> 2) & 0x07;
          this.bcardBarracksPause.textContent = isPaused ? "▶ Пуск" : "⏸ Пауза";
          this.bcardBarracksPause.classList.toggle("paused", isPaused);

          this.bcardUnitBtns.forEach((btn, idx) => {
            const uCfg = getUnitConfigByKind(this.state.balance, idx);
            if (uCfg) {
              const sup = uCfg.supply_cost ?? (idx === 2 ? 3 : idx === 1 ? 2 : 1);
              const uCost = Math.round(uCfg.cost ?? 0);
              const costStr = uCost > 0 ? ` ${resPairHtml(uCost, ENERGY_ICO_SVG)}` : "";
              this.setHtml(
                btn,
                `<span class="btn-label">${sup > 1 ? `${uCfg.name}${costStr} [${sup}]` : `${uCfg.name}${costStr}`}</span>`,
              );
            }
            btn.classList.toggle("active", unitType === idx);
            btn.disabled = (idx === 1 && b.level < 2) || (idx === 2 && b.level < 3);
          });
        }

        if (!nextLvl) {
          this.bcardUpgrade.disabled = true;
          this.setHtml(this.bcardUpgradeLabel, "Макс. ур.");
        } else if (tierBlocked) {
          this.bcardUpgrade.disabled = true;
          this.setHtml(this.bcardUpgradeLabel, `Нужно Ядро Ур.${b.level}`);
        } else {
          const tCost = nextLvl.trophy_cost ?? 0;
          const eCost = nextLvl.cost ?? 0;
          if (tCost > 0 && eCost <= 0) {
            this.bcardUpgrade.disabled = this.state.trophies < tCost;
            this.setHtml(
              this.bcardUpgradeLabel,
              `Улучшить (${resPairHtml(tCost, ESSENCE_ICO_SVG)})`,
            );
          } else if (tCost > 0) {
            this.bcardUpgrade.disabled =
              this.state.energy < eCost || this.state.trophies < tCost;
            this.setHtml(
              this.bcardUpgradeLabel,
              `Улучшить (${resPairHtml(eCost, ENERGY_ICO_SVG)} ${resPairHtml(tCost, ESSENCE_ICO_SVG)})`,
            );
          } else {
            this.bcardUpgrade.disabled = this.state.energy < eCost;
            this.setHtml(
              this.bcardUpgradeLabel,
              `Улучшить (${resPairHtml(eCost, ENERGY_ICO_SVG)})`,
            );
          }
        }

        this.bcardSell.classList.toggle("hidden", b.kind === 0);
        if (b.kind !== 0) {
          const eRef = this.state.computeSellRefund(b);
          const tRef = this.state.computeSellTrophyRefund(b);
          this.setHtml(
            this.bcardSellLabel,
            tRef > 0
              ? `Продать (${resPairHtml(`+${eRef}`, ENERGY_ICO_SVG)} ${resPairHtml(`+${tRef}`, ESSENCE_ICO_SVG)})`
              : `Продать (${resPairHtml(`+${eRef}`, ENERGY_ICO_SVG)})`,
          );
        }

        this.buildingCard.classList.remove("hidden");
      } else {
        this.buildingCard.classList.add("hidden");
      }
    } else {
      this.buildingCard.classList.add("hidden");
    }
  }

  private ensureSquadButtons(): void {
    if (this.squadButtonsInit) return;
    this.squadButtonsInit = true;
    const makeBtn = (
      className: string,
      text: string,
      title: string,
      onClick: () => void,
    ): HTMLButtonElement => {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = className;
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

    this.squadBaseBtn = makeBtn("squad-pill", "База", "Переключиться на Базу [~ / Q / Tab]", () =>
      this.controls?.selectSquad(0),
    );
    this.squadDronesBtn = makeBtn(
      "squad-pill combat",
      "Дроны · 0",
      "Переключиться на Дронов [E / Tab]",
      () => this.controls?.selectSquad(1),
    );
    this.squadRfBtn = makeBtn(
      "squad-pill combat",
      "↻ Подкреп",
      "Новые дроны из казарм автоматически летят в отряд",
      () => this.controls?.toggleReinforce(1),
    );
    this.squadHomeBtn = makeBtn(
      "squad-pill",
      "⌂ Домой",
      "Вернуть дронов на базу в режим патруля",
      () => this.controls?.recallSquadHome(1),
    );
  }

  renderSquadBar(): void {
    if (this.state.playerId === null) {
      if (this.lastSquadBarKey !== "none") {
        this.lastSquadBarKey = "none";
        this.squadBar.classList.add("hidden");
      }
      return;
    }
    this.ensureSquadButtons();
    let totalDrones = 0;
    for (const u of this.state.units.values()) {
      if (u.ownerId === this.state.playerId) totalDrones++;
    }
    const isDrones = this.state.cameraAnchor === "drones";
    const rfOn = this.state.reinforceSquad > 0;
    const key = `${isDrones ? 1 : 0}:${rfOn ? 1 : 0}:${totalDrones}`;
    if (key === this.lastSquadBarKey) return;
    this.lastSquadBarKey = key;

    this.squadBar.classList.remove("hidden");
    this.squadBaseBtn.classList.toggle("active", !isDrones);
    this.squadDronesBtn.classList.toggle("active", isDrones);
    this.setText(this.squadDronesBtn, `Дроны · ${totalDrones}`);
    this.squadRfBtn.classList.toggle("hidden", !isDrones);
    this.squadRfBtn.classList.toggle("active", isDrones && rfOn);
    this.setText(this.squadRfBtn, rfOn ? "↻ Подкреп: ВКЛ" : "↻ Подкреп");
    this.squadHomeBtn.classList.toggle("hidden", !isDrones);
  }

  sync(): void {
    this.updateHqStatusUi();
    this.updateToolbarUi();
  }

  updateMatchLeaderboard(entries: LeaderboardEntry[]): void {
    const top = entries.slice(0, 5);
    let key = String(this.state.playerId ?? "");
    for (let i = 0; i < top.length; i++) {
      const e = top[i];
      const name = this.state.playerNames.get(e.playerId) ?? `#${e.playerId}`;
      key += `|${e.playerId}:${e.score}:${name}`;
    }
    if (this.lastLeaderboardKey === key) return;
    this.lastLeaderboardKey = key;

    this.hudLeaderboard.innerHTML = "";
    top.forEach((entry, idx) => {
      const li = document.createElement("li");
      li.className = "lb-item";
      const isSelf = entry.playerId === this.state.playerId;
      if (isSelf) li.classList.add("is-self");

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

      left.appendChild(rank);
      left.appendChild(nameEl);
      li.appendChild(left);
      li.appendChild(scoreEl);
      this.hudLeaderboard.appendChild(li);
    });
  }

  updateSnapshotStats(): void {
    const eCap = this.state.getEnergyCap();
    let income = 0;
    let totalHp = 0;
    let totalMaxHp = 0;
    if (this.state.playerId !== null) {
      for (const b of this.state.buildings.values()) {
        if (b.ownerId !== this.state.playerId) continue;
        totalMaxHp += Math.max(0, b.maxHp);
        if (b.hp <= 0) continue;
        totalHp += b.hp;
        const cfg = getBuildingConfigByKind(this.state.balance, b.kind);
        income += cfg?.levels[b.level - 1]?.income_per_sec ?? 0;
      }
    }
    this.setText(this.hudEnergy, `${Math.floor(this.state.energy)} / ${Math.floor(eCap)}`);
    this.setText(this.hudEnergyRate, `+${Math.round(income)}/с`);
    this.setText(this.hudTrophies, `${Math.floor(this.state.trophies)}`);
    this.trophyChip?.classList.remove("at-cap");
    this.updateHqStatusUi();
    if (this.hudIntegrityBtn && this.hudIntegrityFill && this.hudIntegrityPct) {
      const ratio = totalMaxHp > 0 ? Math.max(0, Math.min(1, totalHp / totalMaxHp)) : 0;
      const pct = Math.round(ratio * 100);
      const underAttack = performance.now() - this.state.lastBaseDamagedAtMs < 3500;
      const intKey = `${pct}:${underAttack ? 1 : 0}`;
      if (this.lastIntegrityKey !== intKey) {
        this.lastIntegrityKey = intKey;
        this.setWidth(this.hudIntegrityFill, `${pct}%`);
        this.setText(this.hudIntegrityPct, `${pct}%`);
        this.hudIntegrityBtn.classList.toggle("under-attack", underAttack);
        this.hudIntegrityBtn.classList.toggle("state-warn", !underAttack && pct < 70 && pct >= 35);
        this.hudIntegrityBtn.classList.toggle("state-crit", !underAttack && pct < 35);
      }
    }
    this.setText(this.hudUnits, `${this.state.unitCount} / ${this.state.unitCap}`);
    this.setText(this.hudTick, this.state.tick.toString());
    this.setText(
      this.hudEntities,
      String(this.state.buildings.size + this.state.units.size + this.state.projectiles.size),
    );
    this.updateToolbarUi();
  }

  setFps(fps: number): void {
    this.setText(this.hudFps, fps.toString());
  }

  setTps(tps: number): void {
    this.setText(this.hudTps, String(tps));
  }

  setPing(pingMs: number): void {
    this.setText(this.hudPing, pingMs.toString());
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
    this.lastSquadBarKey = "";
    this.lastLeaderboardKey = "";
    this.lastIntegrityKey = "";
    this.lastHqLevelText = "";
    this.lastHqReady = null;
    this.setHtml(this.hudLeaderboard, "");
  }

  setGameOverStats(score: number, survivalSec: number, kills: number, buildingsDestroyed: number): void {
    this.goScore.textContent = score.toString();
    this.goTime.textContent = `${survivalSec} с`;
    this.goKills.textContent = kills.toString();
    this.goBuildings.textContent = buildingsDestroyed.toString();
  }
}
