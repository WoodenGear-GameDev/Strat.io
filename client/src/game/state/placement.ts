import { getBuildingConfigByKind, getNodeHexRadius } from "../balance.ts";
import {
  collectRhombuses,
  coreHexRadius,
  findLocalRhombusVerts,
  getHexSize,
  hexKey,
  hexToRel,
  insertHexDisk,
  isLargeBuilding,
  relToHexRound,
  triKey,
  triNeighbors,
  type HexCoord,
  type Rhombus,
} from "../hex.ts";
import type { ClientGameState } from "./index.ts";
import type { BuildPreview } from "./fsm.ts";

export function getOpenLargeHexesForState(
  state: ClientGameState,
  ownerId: number | null = state.playerId,
): Map<string, HexCoord> {
  const open = new Map<string, HexCoord>();
  if (ownerId === null) return open;

  const isOwn = ownerId === state.playerId;
  let hqLevel = 1;
  for (const b of state.buildings.values()) {
    if (b.ownerId === ownerId && b.kind === 0) {
      hqLevel = b.level + (isOwn ? state.getPendingUpgradeLevel(b.id) : 0);
      break;
    }
  }

  const coreR = coreHexRadius(hqLevel);
  insertHexDisk(0, 0, coreR, open);

  const zone = state.zones.get(ownerId);
  const isHive = zone !== undefined && (zone.flags & 16) !== 0;
  if (hqLevel >= 3 || isHive) {
    const nodeHexR = getNodeHexRadius(state.balance);
    const hexSize = getHexSize(state.balance);
    for (const b of state.buildings.values()) {
      if (b.ownerId === ownerId && b.kind === 5 && b.hp > 0 && !(isOwn && state.isBuildingPendingSold(b.id))) {
        const centerAnchor = relToHexRound(b.relX, b.relY, hexSize);
        insertHexDisk(centerAnchor.q, centerAnchor.r, nodeHexR, open);
      }
    }
    if (isOwn) {
      for (const entry of state.pendingActions) {
        if (entry.action.kind === "build" && entry.action.buildingKind === 5) {
          const centerAnchor = relToHexRound(entry.action.relX, entry.action.relY, hexSize);
          insertHexDisk(centerAnchor.q, centerAnchor.r, nodeHexR, open);
        }
      }
    }
  }

  return open;
}

export function getOccupiedTrisForState(
  state: ClientGameState,
  ownerId: number | null = state.playerId,
  rhombuses?: Rhombus[],
  includeRuins = true,
): Set<string> {
  const occupied = new Set<string>();
  if (ownerId === null) return occupied;
  const open = getOpenLargeHexesForState(state, ownerId);
  const list = rhombuses ?? collectRhombuses(open);

  const isOwn = ownerId === state.playerId;
  const markFootprint = (kind: number, relX: number, relY: number) => {
    if (isLargeBuilding(kind)) {
      const h = relToHexRound(relX, relY);
      for (let s = 0; s < 6; s++) {
        occupied.add(triKey(h.q, h.r, s));
      }
    } else {
      let best: Rhombus | null = null;
      let bestD = Infinity;
      for (const rh of list) {
        const d = Math.hypot(rh.center.x - relX, rh.center.y - relY);
        if (d < bestD) {
          bestD = d;
          best = rh;
        }
      }
      if (best) {
        occupied.add(triKey(best.tris[0].q, best.tris[0].r, best.tris[0].s));
        occupied.add(triKey(best.tris[1].q, best.tris[1].r, best.tris[1].s));
      }
    }
  };

  for (const b of state.buildings.values()) {
    if (b.ownerId !== ownerId) continue;
    if (isOwn && state.isBuildingPendingSold(b.id)) continue;
    if (!includeRuins && b.hp <= 0) continue;
    markFootprint(b.kind, b.relX, b.relY);
  }
  if (isOwn) {
    for (const entry of state.pendingActions) {
      if (entry.action.kind === "build") {
        markFootprint(entry.action.buildingKind, entry.action.relX, entry.action.relY);
      }
    }
  }
  return occupied;
}

function pointInQuad(px: number, py: number, verts: Array<{ x: number; y: number }>): boolean {
  if (verts.length < 3) return false;
  let sign = 0;
  for (let i = 0; i < verts.length; i++) {
    const a = verts[i];
    const b = verts[(i + 1) % verts.length];
    const cross = (b.x - a.x) * (py - a.y) - (b.y - a.y) * (px - a.x);
    if (Math.abs(cross) < 1e-4) continue;
    const s = cross > 0 ? 1 : -1;
    if (sign === 0) sign = s;
    else if (sign !== s) return false;
  }
  return true;
}

export function hitTestOwnBuildingForState(
  state: ClientGameState,
  zonePos: { x: number; y: number },
  wx: number,
  wy: number,
  isTouch: boolean,
): number | null {
  if (state.playerId === null) return null;
  const relX = wx - zonePos.x;
  const relY = wy - zonePos.y;
  const hexSize = getHexSize(state.balance);
  const cursorHex = relToHexRound(relX, relY, hexSize);

  // Pass 1: Exact geometric hit (exact hex for large buildings, exact rhombus polygon for generators)
  for (const b of state.buildings.values()) {
    if (b.ownerId !== state.playerId || b.hp <= 0 || state.isBuildingPendingSold(b.id)) continue;
    if (isLargeBuilding(b.kind)) {
      const bh = relToHexRound(b.relX, b.relY, hexSize);
      if (bh.q === cursorHex.q && bh.r === cursorHex.r) {
        return b.id;
      }
    } else {
      const verts = findLocalRhombusVerts(b.relX, b.relY, hexSize);
      if (verts && pointInQuad(relX, relY, verts)) {
        return b.id;
      }
    }
  }

  // Pass 2: Small radius fallback for touch screens or exact border clicks
  const pad = isTouch ? 6 : 1.5;
  let foundId: number | null = null;
  let bestDist = Infinity;
  for (const b of state.buildings.values()) {
    if (b.ownerId !== state.playerId || b.hp <= 0 || state.isBuildingPendingSold(b.id)) continue;
    const r = isLargeBuilding(b.kind) ? 28 : 16;
    const d = Math.hypot(relX - b.relX, relY - b.relY);
    if (d <= r + pad && d < bestDist) {
      bestDist = d;
      foundId = b.id;
    }
  }
  return foundId;
}

export function resolveBuildPreviewForState(
  state: ClientGameState,
  kind: number,
  relX: number,
  relY: number,
  useExistingSnap = false,
): BuildPreview | null {
  if (state.playerId === null || kind === 0) return null;
  const hexSize = getHexSize(state.balance);
  const openHexes = getOpenLargeHexesForState(state);
  const rhombuses = collectRhombuses(openHexes, hexSize);
  const occupiedTris = getOccupiedTrisForState(state, state.playerId, rhombuses, true);
  const liveTris = getOccupiedTrisForState(state, state.playerId, rhombuses, false);
  const cfg = getBuildingConfigByKind(state.balance, kind);

  let pendingKindCount = 0;
  for (const entry of state.pendingActions) {
    if (entry.action.kind === "build" && entry.action.buildingKind === kind) {
      pendingKindCount++;
    }
  }
  const hq = state.getHqBuilding();
  const effHqLevel = (hq?.level ?? 1) + (hq ? state.getPendingUpgradeLevel(hq.id) : 0);
  let withinLimit = !(kind === 5 && effHqLevel < 3);
  if (withinLimit && cfg?.max_per_player !== undefined) {
    let count = pendingKindCount;
    for (const b of state.buildings.values()) {
      if (b.ownerId === state.playerId && b.kind === kind && b.hp > 0 && !state.isBuildingPendingSold(b.id)) {
        count++;
      }
    }
    withinLimit = count < cfg.max_per_player;
  }

  const cost = cfg?.levels[0]?.cost ?? 0;
  const tCost = state.dynamicBuildTrophyCost(kind, pendingKindCount);
  const affordable = !!cfg && state.getEffectiveEnergy() >= cost && state.getEffectiveTrophies() >= tCost;

  const isHexAdjacent = (q: number, r: number): boolean => {
    for (let s = 0; s < 6; s++) {
      for (const nt of triNeighbors(q, r, s)) {
        if (liveTris.has(triKey(nt.q, nt.r, nt.s))) return true;
      }
    }
    return false;
  };

  const isRhombusAdjacent = (rh: Rhombus): boolean => {
    for (const t of rh.tris) {
      for (const nt of triNeighbors(t.q, t.r, t.s)) {
        if (liveTris.has(triKey(nt.q, nt.r, nt.s))) return true;
      }
    }
    return false;
  };

  if (isLargeBuilding(kind)) {
    // Strictly select the exact hex under the cursor — never jump 50px to a neighbor hex.
    const chosenHex = relToHexRound(relX, relY, hexSize);
    const centerRel = hexToRel(chosenHex.q, chosenHex.r, hexSize);
    const insideTerritory = openHexes.has(hexKey(chosenHex.q, chosenHex.r));
    const overlapsExisting = [0, 1, 2, 3, 4, 5].some((s) =>
      occupiedTris.has(triKey(chosenHex.q, chosenHex.r, s)),
    );
    const adjacent = isHexAdjacent(chosenHex.q, chosenHex.r);
    const footprintValid = insideTerritory && !overlapsExisting && adjacent;
    return {
      isLarge: true,
      centerRel,
      rhombusVerts: null,
      insideTerritory,
      overlapsExisting,
      footprintValid,
      withinLimit,
      affordable,
      valid: !!cfg && footprintValid && withinLimit && affordable,
    };
  }

  // Small building (Rhombus = 2 triangles inside a single hex):
  // Pick ONLY the exact rhombus containing the cursor (or tightest nearest <= 20px), never jumping to another cell.
  let picked: Rhombus | null = null;
  for (const rh of rhombuses) {
    if (pointInQuad(relX, relY, rh.verts)) {
      picked = rh;
      break;
    }
  }
  if (!picked) {
    let bestDist = useExistingSnap ? 6 : 20;
    for (const rh of rhombuses) {
      const d = Math.hypot(rh.center.x - relX, rh.center.y - relY);
      if (d <= bestDist) {
        bestDist = d;
        picked = rh;
      }
    }
  }

  if (!picked) {
    const fallbackVerts = findLocalRhombusVerts(relX, relY, hexSize);
    return {
      isLarge: false,
      centerRel: { x: relX, y: relY },
      rhombusVerts: fallbackVerts,
      insideTerritory: false,
      overlapsExisting: false,
      footprintValid: false,
      withinLimit,
      affordable,
      valid: false,
    };
  }

  const overlapsExisting =
    occupiedTris.has(triKey(picked.tris[0].q, picked.tris[0].r, picked.tris[0].s)) ||
    occupiedTris.has(triKey(picked.tris[1].q, picked.tris[1].r, picked.tris[1].s));
  const footprintValid = !overlapsExisting && isRhombusAdjacent(picked);

  return {
    isLarge: false,
    centerRel: picked.center,
    rhombusVerts: picked.verts,
    insideTerritory: true,
    overlapsExisting,
    footprintValid,
    withinLimit,
    affordable,
    valid: !!cfg && footprintValid && withinLimit && affordable,
  };
}
