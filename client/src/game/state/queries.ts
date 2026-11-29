import {
  getBuildingConfigByKind,
  getEngineTrophyCost,
  getNodeTrophyCost,
} from "../balance.ts";
import { beaconExtRadius, type Point2D } from "../hex.ts";
import type { SnapshotBuilding } from "../protocol.ts";
import type { ClientGameState } from "./index.ts";
import type { VisionCircle } from "./types.ts";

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
  const hqLevel = state.getHqLevel();
  const hqCfg = getBuildingConfigByKind(state.balance, 0);
  const next = hqCfg?.levels[hqLevel];
  if (!next) return false;
  return state.energy >= (next.cost ?? 0) && state.trophies >= (next.trophy_cost ?? 0);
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

export function getSquadSummariesOf(
  state: ClientGameState,
): Array<{ squad: number; count: number }> {
  if (state.playerId === null) return [];
  const counts = new Map<number, number>();
  for (const u of state.units.values()) {
    if (u.ownerId !== state.playerId) continue;
    counts.set(u.squad, (counts.get(u.squad) ?? 0) + 1);
  }
  const list: Array<{ squad: number; count: number }> = [
    { squad: 0, count: counts.get(0) ?? 0 },
  ];
  const combatIds = Array.from(counts.keys())
    .filter((s) => s > 0)
    .sort((a, b) => a - b);
  for (const sid of combatIds) {
    list.push({ squad: sid, count: counts.get(sid) ?? 0 });
  }
  return list;
}

const dronePtsPool: Point2D[] = [];
const dronePtsBuf: Point2D[] = [];
const focusZonePosScratch: Point2D = { x: 0, y: 0 };
const unitVisionPosScratch: Point2D = { x: 0, y: 0 };

function pushDronePt(x: number, y: number): void {
  const idx = dronePtsBuf.length;
  let pt = dronePtsPool[idx];
  if (!pt) {
    pt = { x, y };
    dronePtsPool.push(pt);
  } else {
    pt.x = x;
    pt.y = y;
  }
  dronePtsBuf.push(pt);
}

export function getDroneFocusTargetOf(
  state: ClientGameState,
  alpha: number,
  commit = true,
): Point2D | null {
  if (state.playerId === null) return null;

  // When drones have an active target, lock the camera directly on the target (live building or waypoint)
  // instead of pulling back to the trailing squad centroid when front drones die.
  const activeOrder = state.squadOrders.get(1);
  if (activeOrder) {
    if (activeOrder.focusBuildingId !== undefined) {
      const fb = state.buildings.get(activeOrder.focusBuildingId);
      if (fb && fb.hp > 0) {
        const fz = state.getZoneRenderPos(fb.ownerId, alpha, focusZonePosScratch) ?? state.zones.get(fb.ownerId);
        if (fz) {
          return { x: fz.x + fb.relX, y: fz.y + fb.relY };
        }
      }
      const fa = state.attractors.find((a) => a.id === activeOrder.focusBuildingId && a.hp > 0);
      if (fa) {
        return { x: fa.x, y: fa.y };
      }
    }
    return { x: activeOrder.x, y: activeOrder.y };
  }

  // Single-squad mode: track combat squad (squad === 1) if any exist, otherwise track patrolling drones (squad === 0)
  let targetSquad = 1;
  let hasCombat = false;
  for (const u of state.units.values()) {
    if (u.ownerId === state.playerId && u.squad > 0) {
      hasCombat = true;
      targetSquad = u.squad;
      break;
    }
  }
  if (!hasCombat) {
    targetSquad = 0;
  }

  const pts = dronePtsBuf;
  pts.length = 0;
  for (const u of state.units.values()) {
    if (u.ownerId !== state.playerId || u.squad !== targetSquad) continue;
    const pos = state.getUnitRenderPos(u.id, alpha, unitVisionPosScratch);
    pushDronePt(pos ? pos.x : u.x, pos ? pos.y : u.y);
  }

  // If frozen at leader's death spot, hold until a drone of this squad catches up
  if (state.droneFreezeHold && state.droneFreezeHold.squad === targetSquad) {
    let caughtUp = false;
    for (const p of pts) {
      if (Math.hypot(p.x - state.droneFreezeHold.x, p.y - state.droneFreezeHold.y) <= 180) {
        caughtUp = true;
        break;
      }
    }
    if (!caughtUp) {
      return { x: state.droneFreezeHold.x, y: state.droneFreezeHold.y };
    }
    if (commit) {
      state.droneFreezeHold = null;
    }
  }

  const sameCentroid =
    state.lastSquadCentroidSquad === targetSquad ? state.lastSquadCentroid : null;

  if (pts.length > 0) {
    const orderPt = state.squadOrders.get(targetSquad);
    if (targetSquad > 0 && state.reinforceSquad === targetSquad) {
      const holdRef = sameCentroid ?? orderPt;
      if (holdRef) {
        let minD = Infinity;
        for (const p of pts) {
          const d = Math.hypot(p.x - holdRef.x, p.y - holdRef.y);
          if (d < minD) minD = d;
        }
        if (minD > 420) return holdRef;
      }
    }

    let cx = pts[0].x;
    let cy = pts[0].y;
    if (pts.length > 1) {
      // Smooth Gaussian-weighted cluster center (no discrete lead-drone flips or hard cutoff jumps)
      const invTwoSigma2 = 1 / (2 * 260 * 260);
      if (sameCentroid) {
        cx = sameCentroid.x;
        cy = sameCentroid.y;
      } else {
        let bestScore = -1;
        for (let i = 0; i < pts.length; i++) {
          const pi = pts[i];
          let density = 0;
          for (let j = 0; j < pts.length; j++) {
            const dx = pts[j].x - pi.x;
            const dy = pts[j].y - pi.y;
            density += Math.exp(-(dx * dx + dy * dy) * invTwoSigma2);
          }
          if (orderPt) {
            const od = Math.hypot(pi.x - orderPt.x, pi.y - orderPt.y);
            density /= 1 + od / 1200;
          }
          if (density > bestScore) {
            bestScore = density;
            cx = pi.x;
            cy = pi.y;
          }
        }
      }

      for (let iter = 0; iter < 2; iter++) {
        let sx = 0;
        let sy = 0;
        let wSum = 0;
        for (let i = 0; i < pts.length; i++) {
          const p = pts[i];
          const dx = p.x - cx;
          const dy = p.y - cy;
          const w = Math.exp(-(dx * dx + dy * dy) * invTwoSigma2) + 1e-4;
          sx += p.x * w;
          sy += p.y * w;
          wSum += w;
        }
        if (wSum > 0) {
          cx = sx / wSum;
          cy = sy / wSum;
        }
      }
    }

    const pt = { x: cx, y: cy };
    if (commit) {
      state.lastSquadCentroid = pt;
      state.lastSquadCentroidSquad = targetSquad;
    }
    return pt;
  }

  if (targetSquad > 0 && state.reinforceSquad === targetSquad) {
    const holdRef = sameCentroid ?? state.squadOrders.get(targetSquad);
    if (holdRef) return holdRef;
  }

  return null;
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
    let zx = ownZone.x;
    let zy = ownZone.y;
    if (!zPos) {
      const prevZ = state.prevZones.get(state.playerId);
      if (prevZ) {
        zx = prevZ.x + (ownZone.x - prevZ.x) * alpha;
        zy = prevZ.y + (ownZone.y - prevZ.y) * alpha;
      }
    }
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
    const pos = state.getUnitRenderPos(u.id, alpha, unitVisionPosScratch);
    const x = pos ? pos.x : u.x;
    const y = pos ? pos.y : u.y;
    pushVisionCircle(x, y, unitVisionRadius);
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
    combatLevelSum * (teleport_module_cost ?? 25) +
    dist * teleport_dist_factor +
    Math.abs(targetR - state.rEq) * teleport_ring_penalty;
  return Math.round(raw);
}
