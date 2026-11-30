import {
  getBuildingConfigByKind,
  getEngineTrophyCost,
  getNodeTrophyCost,
} from "../balance.ts";
import { beaconExtRadius, beaconExtensionCenter, type Point2D } from "../hex.ts";
import type { SnapshotBuilding } from "../protocol.ts";
import type { ClientGameState } from "./index.ts";
import type { TeleportValidation, VisionCircle } from "./fsm.ts";

export function getHqBuildingOf(state: ClientGameState): SnapshotBuilding | undefined {
  if (state.playerId === null) return undefined;
  for (const b of state.buildings.values()) {
    if (b.ownerId === state.playerId && b.kind === 0) return b;
  }
  return undefined;
}

export function collectBuildingsByKindOf(
  state: ClientGameState,
  kind: number,
): SnapshotBuilding[] {
  if (state.playerId === null) return [];
  const list: SnapshotBuilding[] = [];
  for (const b of state.buildings.values()) {
    if (b.ownerId === state.playerId && b.kind === kind && b.hp > 0) list.push(b);
  }
  return list;
}

export function dynamicBuildTrophyCostOf(
  state: ClientGameState,
  kind: number,
  extraCount = 0,
): number {
  if (kind === 5) {
    const existing = collectBuildingsByKindOf(state, 5).length + extraCount;
    return getNodeTrophyCost(state.balance, existing);
  }
  if (kind === 6) {
    const existing = collectBuildingsByKindOf(state, 6).length + extraCount;
    return getEngineTrophyCost(state.balance, existing);
  }
  const cfg = getBuildingConfigByKind(state.balance, kind);
  return cfg?.levels[0]?.trophy_cost ?? 0;
}

export function canUpgradeHqOf(state: ClientGameState): boolean {
  if (state.playerId === null) return false;
  const hq = state.getHqBuilding();
  if (!hq) return false;
  const hqLevel = hq.level + state.getPendingUpgradeLevel(hq.id);
  const hqCfg = getBuildingConfigByKind(state.balance, 0);
  const next = hqCfg?.levels[hqLevel];
  if (!next) return false;
  return state.getEffectiveEnergy() >= (next.cost ?? 0) && state.getEffectiveTrophies() >= (next.trophy_cost ?? 0);
}

export function computeSellRefundOf(state: ClientGameState, b: SnapshotBuilding): number {
  if (b.kind === 0) return 0;
  const cfg = getBuildingConfigByKind(state.balance, b.kind);
  if (!cfg) return 0;
  let invested = 0;
  for (let i = 0; i < b.level; i++) {
    invested += cfg.levels[i]?.cost ?? 0;
  }
  const hpRatio = Math.max(0, Math.min(1, b.hp / Math.max(1, b.maxHp)));
  return Math.round(invested * state.balance.world.sell_refund_ratio * hpRatio);
}

export function computeSellTrophyRefundOf(state: ClientGameState, b: SnapshotBuilding): number {
  if (b.kind === 0) return 0;
  const cfg = getBuildingConfigByKind(state.balance, b.kind);
  if (!cfg) return 0;
  let trophies = cfg.levels[0]?.trophy_cost ?? 0;
  for (let i = 1; i < b.level; i++) {
    trophies += cfg.levels[i]?.trophy_cost ?? 0;
  }
  const hpRatio = Math.max(0, Math.min(1, b.hp / Math.max(1, b.maxHp)));
  const refundRatio = state.balance.world.trophy_sell_refund_ratio ?? 0.5;
  return Math.round(trophies * refundRatio * hpRatio);
}

export function getEnergyCapOf(state: ClientGameState): number {
  const hqLevel = state.getHqLevel();
  const hqCfg = getBuildingConfigByKind(state.balance, 0);
  let cap = hqCfg?.levels[hqLevel - 1]?.energy_cap ?? 0;
  const genCfg = getBuildingConfigByKind(state.balance, 1);
  if (state.playerId !== null && genCfg) {
    for (const b of state.buildings.values()) {
      if (b.ownerId === state.playerId && b.kind === 1 && b.hp > 0) {
        cap += genCfg.levels[b.level - 1]?.energy_cap ?? 0;
      }
    }
  }
  return cap;
}

export function minRadiusForHqOf(
  state: ClientGameState,
  hqLevel: number,
  zoneRadius: number,
): number {
  const ring1R = state.balance.world.ring1_radius;
  const ring2R = state.balance.world.ring2_radius;
  const ringMargin = state.balance.world.ring_margin ?? 60;
  const maxMapR = Math.max(0, state.mapRadius - zoneRadius);
  if (hqLevel <= 1) return 0;
  if (hqLevel === 2) return Math.min(maxMapR, ring1R + zoneRadius + ringMargin);
  return Math.min(maxMapR, ring2R + zoneRadius + ringMargin);
}

const focusPosScratch: Point2D = { x: 0, y: 0 };

function resolveDroneOrderPoint(state: ClientGameState, alpha: number): Point2D | null {
  const order = state.droneOrder;
  if (!order) return null;
  if (order.focusBuildingId !== undefined) {
    const fb = state.buildings.get(order.focusBuildingId);
    if (fb && fb.hp > 0) {
      const fz =
        state.getZoneRenderPos(fb.ownerId, alpha, focusPosScratch) ?? state.zones.get(fb.ownerId);
      if (fz) return { x: fz.x + fb.relX, y: fz.y + fb.relY };
    }
    const fa = state.attractors.find((a) => a.id === order.focusBuildingId && a.hp > 0);
    if (fa) return { x: fa.x, y: fa.y };
  }
  return { x: order.x, y: order.y };
}

export function getDroneFocusTargetOf(state: ClientGameState, alpha: number): Point2D | null {
  if (state.playerId === null) return null;
  return resolveDroneOrderPoint(state, alpha);
}

const visionCirclesPool: VisionCircle[] = [];
const visionCirclesOut: VisionCircle[] = [];

function pushVisionCircle(x: number, y: number, r: number): void {
  const idx = visionCirclesOut.length;
  let item = visionCirclesPool[idx];
  if (!item) {
    item = { x, y, r };
    visionCirclesPool.push(item);
  } else {
    item.x = x;
    item.y = y;
    item.r = r;
  }
  visionCirclesOut.push(item);
}

export function getVisionCirclesOf(
  state: ClientGameState,
  alpha = 1,
  zonePositions?: Map<number, { x: number; y: number; radius: number }>,
): VisionCircle[] {
  visionCirclesOut.length = 0;
  if (state.playerId === null) return visionCirclesOut;

  const zPos = zonePositions?.get(state.playerId);
  const ownZone = zPos ?? state.zones.get(state.playerId);
  if (ownZone) {
    const rPos = zPos ?? state.getZoneRenderPos(state.playerId, alpha, focusPosScratch);
    const zx = rPos ? rPos.x : ownZone.x;
    const zy = rPos ? rPos.y : ownZone.y;
    let turretsCount = 0;
    for (const b of state.buildings.values()) {
      if (b.ownerId === state.playerId && b.kind === 2 && b.hp > 0) {
        turretsCount++;
      }
    }
    const turretBonus = Math.min(
      state.balance.world.turret_vision_cap ?? 240,
      turretsCount * (state.balance.world.turret_vision_per_turret ?? 20),
    );
    const baseVisionExtra = state.balance.world.base_vision_extra ?? 360;
    const nodeVisionExtra = state.balance.world.node_vision_extra ?? 220;
    pushVisionCircle(zx, zy, ownZone.radius + baseVisionExtra + turretBonus);
    for (const b of state.buildings.values()) {
      if (b.ownerId === state.playerId && b.kind === 5 && b.hp > 0) {
        pushVisionCircle(
          zx + b.relX,
          zy + b.relY,
          beaconExtRadius(b.level, state.balance) + nodeVisionExtra,
        );
      }
    }
  }

  const unitVisionRadius = state.balance.world.unit_vision_radius ?? 290;
  for (const u of state.units.values()) {
    if (u.ownerId !== state.playerId) continue;
    const pos = state.getUnitRenderPos(u.id, alpha, focusPosScratch);
    pushVisionCircle(pos ? pos.x : u.x, pos ? pos.y : u.y, unitVisionRadius);
  }

  return visionCirclesOut;
}

export function computeTeleportCostOf(state: ClientGameState, tx: number, ty: number): number {
  if (state.playerId === null) return 0;
  const zone = state.zones.get(state.playerId);
  if (!zone) return 0;
  const dist = Math.hypot(tx - zone.x, ty - zone.y);
  const targetR = Math.hypot(tx, ty);
  let combatLevelSum = 0;
  for (const b of state.buildings.values()) {
    if (b.ownerId === state.playerId && b.hp > 0 && (b.kind === 2 || b.kind === 3 || b.kind === 5)) {
      combatLevelSum += b.level;
    }
  }
  const {
    teleport_base_cost,
    teleport_module_cost,
    teleport_dist_factor,
    teleport_ring_penalty,
  } = state.balance.world;
  const raw =
    teleport_base_cost +
    combatLevelSum * (teleport_module_cost ?? 8) +
    dist * teleport_dist_factor +
    Math.abs(targetR - state.rEq) * teleport_ring_penalty;
  return Math.round(raw);
}

export function validateTeleportTargetOf(
  state: ClientGameState,
  tx: number,
  ty: number,
  zonePositions?: Map<number, { x: number; y: number; radius: number }>,
): TeleportValidation {
  if (state.playerId === null) {
    return { valid: false, cost: 0, inVision: false, reason: "vision" };
  }
  const ownZone = zonePositions?.get(state.playerId) ?? state.zones.get(state.playerId);
  if (!ownZone) {
    return { valid: false, cost: 0, inVision: false, reason: "vision" };
  }
  const cost = computeTeleportCostOf(state, tx, ty);
  const inVision = state.hasVisionAt(tx, ty);
  if (!inVision) {
    return { valid: false, cost, inVision: false, reason: "vision" };
  }
  const r = Math.hypot(tx, ty);
  const minR = minRadiusForHqOf(state, state.getHqLevel(), ownZone.radius);
  if (r < minR) {
    return { valid: false, cost, inVision: true, reason: "min_ring" };
  }
  const maxMapR = Math.max(0, state.mapRadius - ownZone.radius);
  if (r > maxMapR) {
    return { valid: false, cost, inVision: true, reason: "bounds" };
  }
  const zoneClearance = state.balance.world.teleport_zone_clearance;
  if (zonePositions) {
    for (const [pid, other] of zonePositions) {
      if (pid === state.playerId) continue;
      if (Math.hypot(tx - other.x, ty - other.y) < ownZone.radius + other.radius + zoneClearance) {
        return { valid: false, cost, inVision: true, reason: "clearance" };
      }
    }
  } else {
    for (const [pid, other] of state.zones) {
      if (pid === state.playerId) continue;
      if (Math.hypot(tx - other.x, ty - other.y) < ownZone.radius + other.radius + zoneClearance) {
        return { valid: false, cost, inVision: true, reason: "clearance" };
      }
    }
  }
  const nodeClearance = state.balance.world.teleport_node_clearance ?? 50;
  for (const b of state.buildings.values()) {
    if (b.ownerId === state.playerId || b.kind !== 5 || b.hp <= 0) continue;
    const other = zonePositions?.get(b.ownerId) ?? state.zones.get(b.ownerId);
    if (!other) continue;
    const beaconSubR = beaconExtRadius(b.level, state.balance);
    const ext = beaconExtensionCenter(b.relX, b.relY, beaconSubR);
    if (Math.hypot(tx - (other.x + ext.x), ty - (other.y + ext.y)) < ownZone.radius + beaconSubR + nodeClearance) {
      return { valid: false, cost, inVision: true, reason: "clearance" };
    }
  }
  if (state.energy < cost) {
    return { valid: false, cost, inVision: true, reason: "energy" };
  }
  return { valid: true, cost, inVision: true };
}
