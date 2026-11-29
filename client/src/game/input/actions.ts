import { getBuildingConfigByKind, getBuildingRadius } from "../balance.ts";
import {
  encodeBuild,
  encodeRepairBuilding,
  encodeSellBuilding,
  encodeSetBaseMoveOrFocus,
  encodeSetSquadTarget,
  encodeTeleportZone,
  encodeUpgradeBuilding,
} from "../protocol.ts";
import type { TeleportValidation } from "../state/index.ts";
import type { InputController } from "./controller.ts";

export function teleportReasonMessage(reason: TeleportValidation["reason"]): string {
  switch (reason) {
    case "vision":
      return "Гиперпрыжок возможен только в зоне взора дронов или базы";
    case "min_ring":
      return "Гиперпрыжок внутрь младшего кольца запрещён";
    case "bounds":
      return "Гиперпрыжок за пределы арены запрещён";
    case "clearance":
      return "Слишком близко к другой базе или узлу";
    case "energy":
      return "Недостаточно Энергии";
    default:
      return "Гиперпрыжок здесь невозможен";
  }
}

export function findOwnBuildingAt(
  ctrl: InputController,
  wx: number,
  wy: number,
  isTouch: boolean,
): number | null {
  if (ctrl.state.playerId === null) return null;
  const zone =
    ctrl.renderer.getZonePosition(ctrl.state.playerId) ?? ctrl.state.zones.get(ctrl.state.playerId);
  return zone ? ctrl.state.hitTestOwnBuilding(zone, wx, wy, isTouch) : null;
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
    const d = Math.hypot(wx - (z.x + b.relX), wy - (z.y + b.relY));
    if (d <= getBuildingRadius(ctrl.state.balance, b.kind) + pad && d < bestDist) {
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
  if (ctrl.state.interaction.kind !== "action") return;
  const mode = ctrl.state.interaction.action;
  const hitId = findOwnBuildingAt(ctrl, wx, wy, isTouch);
  if (hitId === null) return;
  if (!isDirectClick && ctrl.gesture.kind === "paint" && hitId === ctrl.gesture.lastBuildingId) return;

  const b = ctrl.state.buildings.get(hitId);
  if (!b) return;
  const markActed = () => {
    if (ctrl.gesture.kind === "paint") ctrl.gesture.lastBuildingId = hitId;
  };

  if (mode === "sell") {
    if (b.kind === 0) {
      if (isDirectClick) ctrl.callbacks.onToast("Ядро нельзя снести");
      return;
    }
    if (ctrl.state.isBuildingPendingSold(hitId)) return;
    markActed();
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
    markActed();
    ctrl.transport.send(encodeRepairBuilding(hitId));
    return;
  }

  const cfg = getBuildingConfigByKind(ctrl.state.balance, b.kind);
  const nextLvl = cfg?.levels[b.level];
  const blockedByHq = b.kind !== 0 && b.level >= Math.min(3, ctrl.state.getHqLevel() + 1);
  const affordable =
    !!nextLvl &&
    ctrl.state.energy >= (nextLvl.cost ?? 0) &&
    ctrl.state.trophies >= (nextLvl.trophy_cost ?? 0);
  if (!isDirectClick && (!nextLvl || blockedByHq || !affordable)) return;
  markActed();
  ctrl.transport.send(encodeUpgradeBuilding(hitId));
}

export function tryPaintBuildAtWorld(
  ctrl: InputController,
  wx: number,
  wy: number,
  showFeedbackToast: boolean,
): void {
  if (ctrl.state.playerId === null || ctrl.state.interaction.kind !== "build") return;
  const buildKind = ctrl.state.interaction.buildKind;
  const zone =
    ctrl.renderer.getZonePosition(ctrl.state.playerId) ?? ctrl.state.zones.get(ctrl.state.playerId);
  if (!zone) return;

  const preview = ctrl.state.resolveBuildPreview(buildKind, wx - zone.x, wy - zone.y, false);
  if (!preview) return;
  if (!preview.footprintValid) {
    if (showFeedbackToast) {
      ctrl.callbacks.onToast(
        preview.overlapsExisting ? "Место занято другой постройкой" : "Стройка за пределами зоны",
      );
    }
    return;
  }

  const { x: relX, y: relY } = preview.centerRel;
  const slotKey = `${buildKind}:${relX.toFixed(1)},${relY.toFixed(1)}`;
  const lastSlotKey = ctrl.gesture.kind === "paint" ? ctrl.gesture.lastSlotKey || null : null;
  if (slotKey === lastSlotKey || ctrl.state.isBuildSlotPending(slotKey)) return;

  if (!preview.affordable) {
    if (showFeedbackToast) {
      const tCost = ctrl.state.dynamicBuildTrophyCost(buildKind);
      ctrl.callbacks.onToast(
        ctrl.state.trophies < tCost ? "Недостаточно Эссенции" : "Недостаточно Энергии",
      );
    }
    return;
  }

  if (ctrl.gesture.kind === "paint") ctrl.gesture.lastSlotKey = slotKey;
  ctrl.state.markBuildSlotPending(slotKey);
  ctrl.transport.send(encodeBuild(buildKind, relX, relY));
}

export function tryDragActionAtWorld(
  ctrl: InputController,
  wx: number,
  wy: number,
  isTouch: boolean,
): void {
  if (ctrl.state.interaction.kind === "action") {
    tryActionOnBuildingAtWorld(ctrl, wx, wy, isTouch, false);
  } else if (ctrl.state.interaction.kind === "build") {
    tryPaintBuildAtWorld(ctrl, wx, wy, false);
  }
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
    ctrl.state.focus = "base";
    ctrl.state.camera = { kind: "follow_hq" };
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
    ctrl.state.focus = "base";
    ctrl.state.camera = { kind: "follow_hq" };
    ctrl.transport.send(encodeSetBaseMoveOrFocus(wx, wy, 0));
  } else if (hadFocus) {
    ctrl.state.baseMoveTarget = null;
    ctrl.transport.send(encodeSetBaseMoveOrFocus(wx, wy, 0));
  }
}

export function issueSquadOrder(ctrl: InputController, wx: number, wy: number): void {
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
    const hasBarracks = Array.from(ctrl.state.buildings.values()).some(
      (b) => b.ownerId === ctrl.state.playerId && b.kind === 3 && b.hp > 0,
    );
    ctrl.callbacks.onToast(
      hasBarracks ? "Дроны ещё производятся в казарме" : "Нет дронов — постройте казарму",
    );
    return;
  }

  const focusId = findEnemyBuildingAt(ctrl, wx, wy, false) ?? 0;
  ctrl.state.droneOrder = {
    x: wx,
    y: wy,
    focusBuildingId: focusId !== 0 ? focusId : undefined,
  };
  ctrl.state.focus = "drones";
  ctrl.state.camera = { kind: "follow_drones" };
  ctrl.transport.send(encodeSetSquadTarget(hasCombatSquad ? 1 : 0, wx, wy, focusId));
}

export function handlePrimaryAction(
  ctrl: InputController,
  screenX: number,
  screenY: number,
  isTouch: boolean,
): boolean {
  if (ctrl.state.playerId === null) return false;
  if (isTouch) ctrl.state.lastTouchTapMs = performance.now();

  const w = ctrl.renderer.screenToWorld(screenX, screenY);

  if (ctrl.state.interaction.kind === "teleport") {
    const check = ctrl.state.validateTeleportTarget(w.x, w.y);
    if (isTouch) {
      if (!check.valid && check.reason !== "energy") {
        ctrl.callbacks.onToast(teleportReasonMessage(check.reason));
      } else {
        ctrl.state.interaction = { kind: "teleport", pendingTarget: { x: w.x, y: w.y } };
      }
      ctrl.callbacks.onUiChange();
      return false;
    }
    if (!check.valid) {
      ctrl.callbacks.onToast(teleportReasonMessage(check.reason));
      ctrl.callbacks.onUiChange();
      return false;
    }
    ctrl.transport.send(encodeTeleportZone(w.x, w.y));
    ctrl.state.interaction = { kind: "command" };
    ctrl.state.focus = "base";
    ctrl.state.baseMoveTarget = null;
    ctrl.state.baseFocusBuildingId = null;
    ctrl.state.camera = { kind: "follow_hq" };
    ctrl.callbacks.onUiChange();
    return false;
  }

  const hitBuildingId = findOwnBuildingAt(ctrl, w.x, w.y, isTouch);
  if (hitBuildingId !== null) {
    if (ctrl.state.interaction.kind === "action") {
      tryActionOnBuildingAtWorld(ctrl, w.x, w.y, isTouch, true);
      ctrl.callbacks.onUiChange();
      return true;
    }
    if (ctrl.state.interaction.kind === "build") {
      tryPaintBuildAtWorld(ctrl, w.x, w.y, true);
      return true;
    }
    ctrl.selectBuilding(hitBuildingId);
    return false;
  }

  if (ctrl.state.interaction.kind === "building_card") {
    ctrl.state.interaction = { kind: "command" };
    ctrl.callbacks.onUiChange();
    return false;
  }

  const inBaseArea = ctrl.isPointInBaseBuildArea(w.x, w.y);
  if (inBaseArea) {
    if (ctrl.state.interaction.kind === "build") {
      tryPaintBuildAtWorld(ctrl, w.x, w.y, true);
      return true;
    }
    if (ctrl.state.interaction.kind === "action") {
      ctrl.callbacks.onUiChange();
      return true;
    }
  }

  if (!inBaseArea && (ctrl.state.interaction.kind === "build" || ctrl.state.interaction.kind === "action")) {
    ctrl.state.interaction = { kind: "command" };
  }

  if (!isTouch || ctrl.state.focus === "drones") {
    issueSquadOrder(ctrl, w.x, w.y);
  } else {
    issueBaseOrderAtWorld(ctrl, w.x, w.y, isTouch);
  }
  ctrl.callbacks.onUiChange();
  return false;
}
