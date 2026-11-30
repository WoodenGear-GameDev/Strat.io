import { getBuildingConfigByKind, getUnitConfigByKind } from "../balance.ts";
import { coreHexRadius, getHexSize, hexToRelInto, relToHexRound } from "../hex.ts";
import type { ClientGameState } from "./index.ts";

export type PendingCmdAction =
  | {
      kind: "build";
      buildingKind: number;
      relX: number;
      relY: number;
      slotKey: string;
      energyCost: number;
      trophyCost: number;
    }
  | {
      kind: "sell";
      buildingId: number;
    }
  | {
      kind: "upgrade";
      buildingId: number;
      energyCost: number;
      trophyCost: number;
    }
  | {
      kind: "repair";
      buildingId: number;
    }
  | {
      kind: "configure";
      buildingId: number;
      meta: number;
    }
  | {
      kind: "teleport";
      targetX: number;
      targetY: number;
    };

export interface PendingCmdEntry {
  seq: number;
  sentAt: number;
  action: PendingCmdAction;
}

export const PENDING_CMD_TTL_MS = 1600;
const basePosScratch = { x: 0, y: 0 };
const unitPosScratch = { x: 0, y: 0 };
const hexPosScratch = { x: 0, y: 0 };

export function pruneExpiredPendingCmds(state: ClientGameState, now: number): void {
  if (state.pendingActions.length === 0) return;
  let writeIdx = 0;
  for (let i = 0; i < state.pendingActions.length; i++) {
    const item = state.pendingActions[i];
    if (now - item.sentAt < PENDING_CMD_TTL_MS) {
      state.pendingActions[writeIdx++] = item;
    }
  }
  state.pendingActions.length = writeIdx;
}

export function getEffectiveEnergyOf(state: ClientGameState): number {
  let spent = 0;
  for (let i = 0; i < state.pendingActions.length; i++) {
    const a = state.pendingActions[i].action;
    if (a.kind === "build" || a.kind === "upgrade") {
      spent += a.energyCost;
    }
  }
  return Math.max(0, state.energy - spent);
}

export function getEffectiveTrophiesOf(state: ClientGameState): number {
  let spent = 0;
  for (let i = 0; i < state.pendingActions.length; i++) {
    const a = state.pendingActions[i].action;
    if (a.kind === "build" || a.kind === "upgrade") {
      spent += a.trophyCost;
    }
  }
  return Math.max(0, state.trophies - spent);
}

export function getEffectiveHqLevelOf(state: ClientGameState): number {
  const hq = state.getHqBuilding();
  if (!hq) return 1;
  return Math.min(3, hq.level + state.getPendingUpgradeLevel(hq.id));
}

export function computeOwnBaseSpeed(state: ClientGameState): number {
  if (state.playerId === null) return 0;
  let mass = 0;
  let thrust = 0;
  for (const b of state.buildings.values()) {
    if (b.ownerId !== state.playerId || b.hp <= 0 || state.isBuildingPendingSold(b.id)) continue;
    const effLvl = Math.min(3, b.level + state.getPendingUpgradeLevel(b.id));
    const cfg = getBuildingConfigByKind(state.balance, b.kind);
    const lvl = cfg?.levels[effLvl - 1];
    if (!lvl) continue;
    mass += lvl.mass ?? 0;
    if (b.kind === 6) {
      thrust += lvl.thrust ?? 0;
    }
  }
  for (let i = 0; i < state.pendingActions.length; i++) {
    const a = state.pendingActions[i].action;
    if (a.kind !== "build") continue;
    const cfg = getBuildingConfigByKind(state.balance, a.buildingKind);
    const lvl = cfg?.levels[0];
    if (!lvl) continue;
    mass += lvl.mass ?? 0;
    if (a.buildingKind === 6) {
      thrust += lvl.thrust ?? 0;
    }
  }
  if (thrust <= 0) return 0;
  const maxSpd = state.balance.world.max_base_speed ?? 155;
  return Math.min(maxSpd, thrust / Math.max(1, mass));
}

export function resolveBuildingWorldPos(
  state: ClientGameState,
  buildingId: number,
): { x: number; y: number } | null {
  const fb = state.buildings.get(buildingId);
  if (fb && fb.hp > 0) {
    const z = state.getZoneRenderPos(fb.ownerId, 1, basePosScratch) ?? state.zones.get(fb.ownerId);
    if (z) return { x: z.x + fb.relX, y: z.y + fb.relY };
  }
  const fa = state.attractors.find((a) => a.id === buildingId && a.hp > 0);
  if (fa) return { x: fa.x, y: fa.y };
  return null;
}

export function stepClientPredictions(state: ClientGameState, dtSec: number, now: number): void {
  if (state.playerId === null || dtSec <= 0) return;

  // 1. Base movement prediction
  if (state.zoneMotion.isPredicting(state.playerId)) {
    const speed = computeOwnBaseSpeed(state);
    let target: { x: number; y: number } | null = null;
    let stopDist = 6;
    if (state.baseFocusBuildingId !== null) {
      target = resolveBuildingWorldPos(state, state.baseFocusBuildingId);
      const ownZ = state.zones.get(state.playerId);
      stopDist = (ownZ?.radius ?? 95) + 100;
    } else if (state.baseMoveTarget !== null) {
      target = state.baseMoveTarget;
    }

    const predPos = state.zoneMotion.getPredictedPos(state.playerId, basePosScratch);
    if (speed > 0 && target && predPos) {
      const ownZ = state.zones.get(state.playerId);
      const minR = ownZ ? state.minRadiusForHq(state.getHqLevel(), ownZ.radius) : 0;
      let tx = target.x;
      let ty = target.y;
      const tR = Math.hypot(tx, ty);
      if (minR > 0 && tR < minR && tR > 0.001) {
        tx = (tx / tR) * minR;
        ty = (ty / tR) * minR;
      }
      const dx = tx - predPos.x;
      const dy = ty - predPos.y;
      const dist = Math.hypot(dx, dy);
      if (dist > stopDist) {
        const vx = (dx / dist) * speed;
        const vy = (dy / dist) * speed;
        const moved = state.zoneMotion.stepPrediction(state.playerId, vx, vy, dtSec, 130);
        if (moved && ownZ && (moved.dx !== 0 || moved.dy !== 0)) {
          const attachR = ownZ.radius + 120;
          const attachR2 = attachR * attachR;
          for (const u of state.units.values()) {
            if (u.ownerId !== state.playerId || u.squad !== 0 || state.unitMotion.isPredicting(u.id)) {
              continue;
            }
            const ux = u.x - ownZ.x;
            const uy = u.y - ownZ.y;
            if (ux * ux + uy * uy <= attachR2) {
              state.unitMotion.shiftVisualOffset(u.id, moved.dx, moved.dy);
            }
          }
        }
      }
    }
  }

  // 2. Drone squad movement prediction
  let droneTarget: { x: number; y: number } | null = null;
  if (state.droneOrder) {
    if (state.droneOrder.focusBuildingId !== undefined) {
      droneTarget = resolveBuildingWorldPos(state, state.droneOrder.focusBuildingId) ?? {
        x: state.droneOrder.x,
        y: state.droneOrder.y,
      };
    } else {
      droneTarget = { x: state.droneOrder.x, y: state.droneOrder.y };
    }
  } else {
    const ownZ = state.getZoneRenderPos(state.playerId, 1, basePosScratch) ?? state.zones.get(state.playerId);
    if (ownZ) {
      droneTarget = { x: ownZ.x, y: ownZ.y };
    }
  }

  if (droneTarget) {
    for (const u of state.units.values()) {
      if (u.ownerId !== state.playerId || !state.unitMotion.isPredicting(u.id)) continue;
      const pos = state.unitMotion.getPredictedPos(u.id, unitPosScratch);
      if (!pos) continue;
      const dx = droneTarget.x - pos.x;
      const dy = droneTarget.y - pos.y;
      const dist = Math.hypot(dx, dy);
      if (dist <= 44) continue;
      const spd = getUnitConfigByKind(state.balance, u.kind)?.speed ?? 190;
      const vx = (dx / dist) * spd;
      const vy = (dy / dist) * spd;
      state.unitMotion.stepPrediction(u.id, vx, vy, dtSec, 140);
    }
  }

  pruneExpiredPendingCmds(state, now);
}

export function getOpenLargeHexCountEstimate(state: ClientGameState): number {
  const hqLvl = getEffectiveHqLevelOf(state);
  const coreR = coreHexRadius(hqLvl);
  return 1 + 3 * coreR * (coreR + 1);
}

export function getPendingHexCenterRel(
  state: ClientGameState,
  relX: number,
  relY: number,
): { x: number; y: number } {
  const hexSize = getHexSize(state.balance);
  const h = relToHexRound(relX, relY, hexSize);
  const p = hexToRelInto(h.q, h.r, hexSize, hexPosScratch);
  return { x: p.x, y: p.y };
}
