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
  const zone = ctrl.state.zones.get(ctrl.state.playerId);
  if (!zone) return null;
  const pad = isTouch ? 4 : 2;
  let foundId: number | null = null;
  let bestDist = Infinity;
  for (const b of ctrl.state.buildings.values()) {
    if (b.ownerId !== ctrl.state.playerId || b.hp <= 0) continue;
    const r = getBuildingRadius(ctrl.state.balance, b.kind);
    const bx = zone.x + b.relX;
    const by = zone.y + b.relY;
    const d = Math.hypot(wx - bx, wy - by);
    if (d <= r + pad && d < bestDist) {
      bestDist = d;
      foundId = b.id;
    }
  }
  return foundId;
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
    const z = ctrl.state.zones.get(b.ownerId);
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
    ctrl.lastActedBuildingId = hitId;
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
  const zone = ctrl.state.zones.get(ctrl.state.playerId);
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
  if (slotKey === ctrl.lastPaintedSlotKey) return;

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
  ctrl.transport.send(encodeBuild(ctrl.state.buildKind, relX, relY));
}

export function issueSquadOrder(
  ctrl: InputController,
  wx: number,
  wy: number,
  fallbackToCombat: boolean,
): void {
  const summaries = ctrl.state.getSquadSummaries();
  let targetSquad = ctrl.state.activeSquad;
  const garrison = summaries.find((s) => s.squad === 0)?.count ?? 0;
  const combat = summaries.filter((s) => s.squad > 0 && s.count > 0);

  if (targetSquad === 0 && garrison === 0) {
    if (fallbackToCombat && combat.length > 0) {
      targetSquad = combat[0].squad;
      ctrl.state.activeSquad = targetSquad;
    } else {
      ctrl.callbacks.onToast(
        combat.length > 0
          ? "На базе нет свободных дронов — выберите отряд"
          : "Нет дронов — постройте казарму",
      );
      return;
    }
  }

  const focusId = findEnemyBuildingAt(ctrl, wx, wy, false) ?? 0;
  if (targetSquad === 0) {
    ctrl.state.pendingNewSquadTarget = {
      x: wx,
      y: wy,
      focusBuildingId: focusId !== 0 ? focusId : undefined,
    };
    ctrl.state.pendingNewSquadPrevIds = new Set(combat.map((c) => c.squad));
  }

  ctrl.state.armyMode = 1;
  ctrl.state.rallyPoint = { x: wx, y: wy };
  if (targetSquad > 0) {
    ctrl.state.squadOrders.set(targetSquad, {
      x: wx,
      y: wy,
      focusBuildingId: focusId !== 0 ? focusId : undefined,
    });
    ctrl.renderer.resumeFollow();
  }
  if (focusId !== 0 || targetSquad > 0) {
    ctrl.transport.send(encodeSetSquadTarget(targetSquad, wx, wy, focusId));
  } else {
    ctrl.transport.send(encodeArmyCommand(targetSquad, 1, wx, wy));
  }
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

  if (ctrl.state.actionMode !== null) {
    ctrl.state.selectedBuildingId = null;
    ctrl.state.pendingTeleport = null;
    tryActionOnBuildingAtWorld(ctrl, w.x, w.y, isTouch, true);
    ctrl.callbacks.onUiChange();
    return true;
  }

  const hitBuildingId = findOwnBuildingAt(ctrl, w.x, w.y, isTouch);
  if (hitBuildingId !== null) {
    ctrl.state.selectedBuildingId = hitBuildingId;
    ctrl.state.pendingTeleport = null;
    ctrl.callbacks.onUiChange();
    return false;
  }

  const hadSelection = ctrl.state.selectedBuildingId !== null;
  ctrl.state.selectedBuildingId = null;

  if (ctrl.state.teleportSelectMode) {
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

  if (ctrl.state.buildKind !== null) {
    tryPaintBuildAtWorld(ctrl, w.x, w.y, !hadSelection);
    if (hadSelection) ctrl.callbacks.onUiChange();
    return true;
  }

  if (ctrl.state.rallySelectMode) {
    ctrl.sendRally(screenX, screenY);
    return false;
  }

  // Base selected (squad 0): click on specific enemy building focuses turrets + moves Engines;
  // click on empty ground moves base (if Engines exist) and clears base focus.
  const enemyBid = findEnemyBuildingAt(ctrl, w.x, w.y, isTouch);
  if (enemyBid !== null) {
    ctrl.state.baseFocusBuildingId = enemyBid;
    ctrl.state.baseMoveTarget = null;
    ctrl.transport.send(encodeSetBaseMoveOrFocus(w.x, w.y, enemyBid));
  } else {
    const hadFocus = ctrl.state.baseFocusBuildingId !== null;
    ctrl.state.baseFocusBuildingId = null;
    const hasEngine = Array.from(ctrl.state.buildings.values()).some(
      (b) => b.ownerId === ctrl.state.playerId && b.kind === 6 && b.hp > 0,
    );
    if (hasEngine) {
      ctrl.state.baseMoveTarget = { x: w.x, y: w.y };
      ctrl.transport.send(encodeSetBaseMoveOrFocus(w.x, w.y, 0));
    } else if (hadFocus) {
      ctrl.state.baseMoveTarget = null;
      ctrl.transport.send(encodeSetBaseMoveOrFocus(w.x, w.y, 0));
    }
  }

  ctrl.callbacks.onUiChange();
  return false;
}
