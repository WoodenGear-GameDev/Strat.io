import { getBuildingConfigByKind, getBuildingRadius } from "../balance.ts";
import {
  encodeArmyCommand,
  encodeBuild,
  encodeRepairBuilding,
  encodeSellBuilding,
  encodeSetBaseMoveOrFocus,
  encodeSetSquadTarget,
  encodeTeleportZone,
  encodeUpgradeBuilding,
} from "../protocol.ts";
import type { InputController } from "./controller.ts";

export function findOwnBuildingAt(
  ctrl: InputController,
  wx: number,
  wy: number,
  isTouch: boolean,
): number | null {
  if (ctrl.state.playerId === null) return null;
  const zone =
    ctrl.renderer.getZonePosition(ctrl.state.playerId) ?? ctrl.state.zones.get(ctrl.state.playerId);
  if (!zone) return null;
  return ctrl.state.hitTestOwnBuilding(zone, wx, wy, isTouch);
}

export function findEnemyBuildingAt(
  ctrl: InputController,
  wx: number,
  wy: number,
  isTouch: boolean,
): number | null {
  if (ctrl.state.playerId === null) return null;
  const pad = isTouch ? 10 : 6;
  let foundId: number | null = null;
  let bestDist = Infinity;
  for (const b of ctrl.state.buildings.values()) {
    if (b.ownerId === ctrl.state.playerId || b.hp <= 0) continue;
    const z = ctrl.renderer.getZonePosition(b.ownerId) ?? ctrl.state.zones.get(b.ownerId);
    if (!z) continue;
    const r = getBuildingRadius(ctrl.state.balance, b.kind);
    const d = Math.hypot(wx - (z.x + b.relX), wy - (z.y + b.relY));
    if (d <= r + pad && d < bestDist) {
      bestDist = d;
      foundId = b.id;
    }
  }
  for (const a of ctrl.state.attractors) {
    if (a.hp <= 0) continue;
    const d = Math.hypot(wx - a.x, wy - a.y);
    if (d <= a.radius + pad && d < bestDist) {
      bestDist = d;
      foundId = a.id;
    }
  }
  return foundId;
}

export function tryActionOnBuildingAtWorld(
  ctrl: InputController,
  wx: number,
  wy: number,
  isTouch: boolean,
  isDirectClick: boolean,
): void {
  const mode = ctrl.state.actionMode;
  if (!mode) return;
  const hitId = findOwnBuildingAt(ctrl, wx, wy, isTouch);
  if (hitId === null) return;
  if (!isDirectClick && hitId === ctrl.lastActedBuildingId) return;

  const b = ctrl.state.buildings.get(hitId);
  if (!b) return;

  if (mode === "sell") {
    if (b.kind === 0) {
      if (isDirectClick) ctrl.callbacks.onToast("Ядро нельзя снести");
      return;
    }
    if (ctrl.state.isBuildingPendingSold(hitId)) return;
    ctrl.lastActedBuildingId = hitId;
    ctrl.state.markBuildingPendingSold(hitId);
    ctrl.transport.send(encodeSellBuilding(hitId));
    return;
  }

  if (mode === "repair") {
    if (b.repairDs > 0) {
      if (isDirectClick) ctrl.callbacks.onToast("Здание уже ремонтируется");
      return;
    }
    if (b.hp >= b.maxHp) {
      if (isDirectClick) ctrl.callbacks.onToast("Здание уже полностью цело");
      return;
    }
    const perHp = ctrl.state.balance.world.repair_energy_per_hp ?? 0.35;
    if (ctrl.state.energy < perHp) {
      if (isDirectClick) ctrl.callbacks.onToast("Недостаточно Энергии");
      return;
    }
    ctrl.lastActedBuildingId = hitId;
    ctrl.transport.send(encodeRepairBuilding(hitId));
    return;
  }

  const cfg = getBuildingConfigByKind(ctrl.state.balance, b.kind);
  const nextLvl = cfg?.levels[b.level];
  const hqLevel = ctrl.state.getHqLevel();
  const maxAllowedLvl = Math.min(3, hqLevel + 1);
  const blockedByHq = b.kind !== 0 && b.level >= maxAllowedLvl;
  const affordable =
    !!nextLvl &&
    ctrl.state.energy >= (nextLvl.cost ?? 0) &&
    ctrl.state.trophies >= (nextLvl.trophy_cost ?? 0);

  if (!isDirectClick && (!nextLvl || blockedByHq || !affordable)) {
    return;
  }
  ctrl.lastActedBuildingId = hitId;
  ctrl.transport.send(encodeUpgradeBuilding(hitId));
}

export function tryPaintBuildAtWorld(
  ctrl: InputController,
  wx: number,
  wy: number,
  showFeedbackToast: boolean,
): void {
  if (ctrl.state.playerId === null || ctrl.state.buildKind === null) return;
  const zone =
    ctrl.renderer.getZonePosition(ctrl.state.playerId) ?? ctrl.state.zones.get(ctrl.state.playerId);
  if (!zone) return;

  const rawRelX = wx - zone.x;
  const rawRelY = wy - zone.y;
  const preview = ctrl.state.resolveBuildPreview(ctrl.state.buildKind, rawRelX, rawRelY, false);
  if (!preview) return;

  if (!preview.footprintValid) {
    if (showFeedbackToast) {
      ctrl.callbacks.onToast(
        preview.overlapsExisting ? "Место занято другой постройкой" : "Стройка за пределами зоны",
      );
    }
    return;
  }

  const relX = preview.centerRel.x;
  const relY = preview.centerRel.y;
  const slotKey = `${ctrl.state.buildKind}:${relX.toFixed(1)},${relY.toFixed(1)}`;
  if (slotKey === ctrl.lastPaintedSlotKey || ctrl.state.isBuildSlotPending(slotKey)) return;

  if (!preview.affordable) {
    if (showFeedbackToast) {
      const tCost = ctrl.state.dynamicBuildTrophyCost(ctrl.state.buildKind);
      ctrl.callbacks.onToast(
        ctrl.state.trophies < tCost ? "Недостаточно Эссенции" : "Недостаточно Энергии",
      );
    }
    return;
  }

  ctrl.lastPaintedSlotKey = slotKey;
  ctrl.state.markBuildSlotPending(slotKey);
  if (ctrl.state.buildKind === 6 && !ctrl.state.engineHintShown) {
    const hasEngine = Array.from(ctrl.state.buildings.values()).some(
      (b) => b.ownerId === ctrl.state.playerId && b.kind === 6 && b.hp > 0,
    );
    if (!hasEngine) {
      ctrl.state.engineHintShown = true;
      ctrl.callbacks.onToast(
        "Движок установлен! ПКМ — движение и фокус базы, ЛКМ — таргет дронов",
        5500,
      );
    }
  } else if (
    ctrl.state.buildKind === 1 &&
    ctrl.state.getHqLevel() === 1 &&
    !ctrl.state.hiveHintShown
  ) {
    const genLimit = ctrl.state.balance.pve?.hive_greedy_lv1_gen_limit ?? 3;
    if (genLimit > 0) {
      let ownGens = 0;
      for (const b of ctrl.state.buildings.values()) {
        if (b.ownerId === ctrl.state.playerId && b.kind === 1 && b.hp > 0) {
          ownGens += 1;
        }
      }
      if (ownGens >= genLimit) {
        ctrl.state.hiveHintShown = true;
        ctrl.callbacks.onToast(
          "Построен 4-й генератор на Lv1 — Улей атакует (дроны Улья проходят сквозь щит!)",
          5500,
        );
      }
    }
  }
  ctrl.transport.send(encodeBuild(ctrl.state.buildKind, relX, relY));
}

export function issueBaseOrderAtWorld(
  ctrl: InputController,
  wx: number,
  wy: number,
  isTouch: boolean,
): void {
  if (ctrl.state.playerId === null) return;
  const enemyBid = findEnemyBuildingAt(ctrl, wx, wy, isTouch);
  if (enemyBid !== null) {
    ctrl.state.baseFocusBuildingId = enemyBid;
    ctrl.state.baseMoveTarget = null;
    if (ctrl.state.cameraAnchor === "hq") ctrl.renderer.resumeFollow();
    ctrl.transport.send(encodeSetBaseMoveOrFocus(wx, wy, enemyBid));
    return;
  }
  const hadFocus = ctrl.state.baseFocusBuildingId !== null;
  ctrl.state.baseFocusBuildingId = null;
  const hasEngine = Array.from(ctrl.state.buildings.values()).some(
    (b) => b.ownerId === ctrl.state.playerId && b.kind === 6 && b.hp > 0,
  );
  if (hasEngine) {
    ctrl.state.baseMoveTarget = { x: wx, y: wy };
    if (ctrl.state.cameraAnchor === "hq") ctrl.renderer.resumeFollow();
    ctrl.transport.send(encodeSetBaseMoveOrFocus(wx, wy, 0));
  } else if (hadFocus) {
    ctrl.state.baseMoveTarget = null;
    ctrl.transport.send(encodeSetBaseMoveOrFocus(wx, wy, 0));
  }
}

export function issueSquadOrder(
  ctrl: InputController,
  wx: number,
  wy: number,
  _fallbackToCombat: boolean,
): void {
  if (ctrl.state.playerId === null) return;
  let totalDrones = 0;
  let hasCombatSquad = false;
  for (const u of ctrl.state.units.values()) {
    if (u.ownerId === ctrl.state.playerId) {
      totalDrones++;
      if (u.squad === 1) hasCombatSquad = true;
    }
  }
  if (totalDrones === 0) {
    ctrl.callbacks.onToast("Нет дронов — постройте казарму");
    return;
  }

  const focusId = findEnemyBuildingAt(ctrl, wx, wy, false) ?? 0;
  const ownZone =
    ctrl.renderer.getZonePosition(ctrl.state.playerId) ?? ctrl.state.zones.get(ctrl.state.playerId);
  const nearBase =
    focusId === 0 &&
    ownZone !== undefined &&
    Math.hypot(wx - ownZone.x, wy - ownZone.y) <= ownZone.radius + 120;

  if (nearBase && ownZone) {
    // Dropping drones near the base immediately returns them to patrol and clears target
    ctrl.state.squadOrders.clear();
    ctrl.state.pendingNewSquadTarget = null;
    ctrl.state.pendingNewSquadPrevIds = null;
    ctrl.state.armyMode = 0;
    ctrl.state.droneFreezeHold = null;
    ctrl.state.activeSquad = 0;
    ctrl.state.lastSquadCentroid = null;
    ctrl.state.lastSquadCentroidSquad = 0;
    ctrl.state.dronesWereNearBase = true;
    if (ctrl.state.cameraAnchor === "drones") {
      ctrl.state.cameraAnchor = "hq";
      ctrl.renderer.resumeFollow();
      ctrl.renderer.flyTo(ownZone.x, ownZone.y);
    }
    ctrl.state.rallySelectMode = false;
    ctrl.transport.send(encodeArmyCommand(1, 0, ownZone.x, ownZone.y));
    return;
  }

  // Keep cameraAnchor unchanged on click; camera auto-switches to Drones only when drones travel far from Base
  ctrl.state.activeSquad = 1;
  ctrl.state.armyMode = 1;
  ctrl.state.rallyPoint = { x: wx, y: wy };
  ctrl.state.pendingNewSquadTarget = null;
  ctrl.state.pendingNewSquadPrevIds = null;
  ctrl.state.squadOrders.set(1, {
    x: wx,
    y: wy,
    focusBuildingId: focusId !== 0 ? focusId : undefined,
  });
  if (ctrl.state.cameraAnchor === "drones") {
    ctrl.renderer.resumeFollow();
  }
  // squad=0 pulls all garrison drones into squad 1 when no combat squad is out; squad=1 retargets active squad 1
  ctrl.transport.send(encodeSetSquadTarget(hasCombatSquad ? 1 : 0, wx, wy, focusId));
}

export function handlePrimaryAction(
  ctrl: InputController,
  screenX: number,
  screenY: number,
  isTouch: boolean,
): boolean {
  if (ctrl.state.playerId === null) return false;

  const minimapHit = ctrl.renderer.hitTestMinimap(screenX, screenY, ctrl.state.mapRadius);
  if (minimapHit) {
    if (ctrl.state.teleportSelectMode) {
      issueSquadOrder(ctrl, minimapHit.x, minimapHit.y, true);
      if (ctrl.state.getDroneFocusTarget(1, false) !== null) {
        ctrl.state.cameraAnchor = "drones";
        ctrl.callbacks.onToast("Дроны летят в точку — выберите место в их взоре");
      } else {
        ctrl.callbacks.onToast("Выпустите дронов — они полетят на разведку");
      }
      ctrl.state.pendingTeleport = null;
      ctrl.callbacks.onUiChange();
      return false;
    }
    if (ctrl.state.rallySelectMode) {
      issueSquadOrder(ctrl, minimapHit.x, minimapHit.y, false);
      ctrl.callbacks.onUiChange();
    } else {
      ctrl.centerOnBase();
    }
    return false;
  }

  const w = ctrl.renderer.screenToWorld(screenX, screenY);

  if (ctrl.state.teleportSelectMode) {
    ctrl.state.selectedBuildingId = null;
    if (!ctrl.state.hasVisionAt(w.x, w.y)) {
      ctrl.callbacks.onToast("Гиперпрыжок возможен только в зоне взора (у дронов)");
      ctrl.callbacks.onUiChange();
      return false;
    }
    const ownZone = ctrl.state.zones.get(ctrl.state.playerId);
    if (ownZone) {
      const minR = ctrl.state.minRadiusForHq(ctrl.state.getHqLevel(), ownZone.radius);
      if (Math.hypot(w.x, w.y) < minR) {
        ctrl.callbacks.onToast("Гиперпрыжок внутрь младшего кольца запрещён");
        ctrl.callbacks.onUiChange();
        return false;
      }
    }
    if (isTouch) {
      ctrl.state.pendingTeleport = { x: w.x, y: w.y };
      ctrl.callbacks.onUiChange();
      return false;
    }
    ctrl.transport.send(encodeTeleportZone(w.x, w.y));
    ctrl.state.teleportSelectMode = false;
    ctrl.state.activeSquad = 0;
    ctrl.state.droneFreezeHold = null;
    ctrl.state.baseMoveTarget = null;
    ctrl.state.baseFocusBuildingId = null;
    ctrl.state.cameraAnchor = "hq";
    ctrl.callbacks.onUiChange();
    return false;
  }

  // 1. Clicking an own building ALWAYS either runs the active panel action (upgrade/repair/sell)
  //    or selects the building and opens its menu.
  const hitBuildingId = findOwnBuildingAt(ctrl, w.x, w.y, isTouch);
  if (hitBuildingId !== null) {
    if (ctrl.state.actionMode !== null) {
      ctrl.state.selectedBuildingId = null;
      ctrl.state.pendingTeleport = null;
      tryActionOnBuildingAtWorld(ctrl, w.x, w.y, isTouch, true);
      ctrl.callbacks.onUiChange();
      return true;
    }
    ctrl.state.selectedBuildingId = hitBuildingId;
    ctrl.state.pendingTeleport = null;
    ctrl.callbacks.onUiChange();
    return false;
  }

  const hadSelection = ctrl.state.selectedBuildingId !== null;
  ctrl.state.selectedBuildingId = null;

  // 2. Empty ground INSIDE the base build area:
  //    - If a build kind is selected -> place building
  //    - If an action mode (upgrade/repair/sell) is selected -> keep mode active without misfiring
  const inBaseArea = ctrl.isPointInBaseBuildArea(w.x, w.y);
  if (inBaseArea) {
    if (ctrl.state.buildKind !== null) {
      tryPaintBuildAtWorld(ctrl, w.x, w.y, !hadSelection);
      if (hadSelection) ctrl.callbacks.onUiChange();
      return true;
    }
    if (ctrl.state.actionMode !== null) {
      ctrl.callbacks.onUiChange();
      return true;
    }
  }

  // 3. Any click/tap OUTSIDE the base (or empty ground inside base in normal mode) ALWAYS controls
  //    drones (PC LMB / touch rally mode) or base (PC RMB / touch base mode), regardless of panel selection.
  //    Clicking outside the base also clears any active build/upgrade/repair/sell mode.
  if (!inBaseArea && (ctrl.state.buildKind !== null || ctrl.state.actionMode !== null)) {
    ctrl.state.buildKind = null;
    ctrl.state.actionMode = null;
    ctrl.lastPaintedSlotKey = null;
    ctrl.lastActedBuildingId = null;
  }
  if (!isTouch || ctrl.state.rallySelectMode) {
    ctrl.sendRally(screenX, screenY);
    return false;
  }

  issueBaseOrderAtWorld(ctrl, w.x, w.y, isTouch);
  ctrl.callbacks.onUiChange();
  return false;
}
