import { type BalanceConfig, DEFAULT_BALANCE, getNodeHexRadius } from "./balance.ts";

export const HEX_SIZE = DEFAULT_BALANCE.world.hex_size;
const SQRT3 = Math.sqrt(3);

export const HEX_EDGE_DIRS: readonly [number, number][] = [
  [1, 0],
  [0, 1],
  [-1, 1],
  [-1, 0],
  [0, -1],
  [1, -1],
];

export interface HexCoord {
  q: number;
  r: number;
}

export interface TriCoord {
  q: number;
  r: number;
  s: number;
}

export interface Point2D {
  x: number;
  y: number;
}

export interface Rhombus {
  tris: [TriCoord, TriCoord];
  center: Point2D;
  verts: [Point2D, Point2D, Point2D, Point2D];
}

export function hexKey(q: number, r: number): string {
  return `${q},${r}`;
}

export function triKey(q: number, r: number, s: number): string {
  return `${q},${r},${s}`;
}

export function isLargeBuilding(kind: number): boolean {
  return kind === 0 || kind === 2 || kind === 3 || kind === 5 || kind === 6;
}

export function getHexSize(balance: BalanceConfig = DEFAULT_BALANCE): number {
  return balance.world.hex_size ?? HEX_SIZE;
}

export function hexToRel(q: number, r: number, hexSize = HEX_SIZE): Point2D {
  return {
    x: hexSize * (SQRT3 * q + (SQRT3 / 2) * r),
    y: hexSize * 1.5 * r,
  };
}

export function hexToRelInto(q: number, r: number, hexSize: number, out: Point2D): Point2D {
  out.x = hexSize * (SQRT3 * q + (SQRT3 / 2) * r);
  out.y = hexSize * 1.5 * r;
  return out;
}

export function relToHexRound(x: number, y: number, hexSize = HEX_SIZE): HexCoord {
  const qf = ((SQRT3 / 3) * x - (1 / 3) * y) / hexSize;
  const rf = ((2 / 3) * y) / hexSize;
  const sf = -qf - rf;

  let rq = Math.round(qf);
  let rr = Math.round(rf);
  const rs = Math.round(sf);

  const dq = Math.abs(rq - qf);
  const dr = Math.abs(rr - rf);
  const ds = Math.abs(rs - sf);

  if (dq > dr && dq > ds) {
    rq = -rr - rs;
  } else if (dr > ds) {
    rr = -rq - rs;
  }

  return { q: rq === 0 ? 0 : rq, r: rr === 0 ? 0 : rr };
}

export function hexDist(q1: number, r1: number, q2: number, r2: number): number {
  return (Math.abs(q1 - q2) + Math.abs(q1 + r1 - q2 - r2) + Math.abs(r1 - r2)) / 2;
}

export function hexVertex(q: number, r: number, i: number, hexSize = HEX_SIZE): Point2D {
  const c = hexToRel(q, r, hexSize);
  const ang = (Math.PI / 3) * i - Math.PI / 6;
  return { x: c.x + Math.cos(ang) * hexSize, y: c.y + Math.sin(ang) * hexSize };
}

export function triNeighbors(q: number, r: number, s: number): TriCoord[] {
  const [dq, dr] = HEX_EDGE_DIRS[s];
  return [
    { q, r, s: (s + 1) % 6 },
    { q, r, s: (s + 5) % 6 },
    { q: q + dq, r: r + dr, s: (s + 3) % 6 },
  ];
}

export function insertHexDisk(
  centerQ: number,
  centerR: number,
  hexR: number,
  out: Map<string, HexCoord>,
): void {
  for (let dq = -hexR; dq <= hexR; dq++) {
    const minDr = Math.max(-hexR, -dq - hexR);
    const maxDr = Math.min(hexR, -dq + hexR);
    for (let dr = minDr; dr <= maxDr; dr++) {
      const q = centerQ + dq;
      const r = centerR + dr;
      out.set(hexKey(q, r), { q, r });
    }
  }
}

export function collectRhombuses(
  openHexes: Map<string, HexCoord>,
  hexSize = HEX_SIZE,
): Rhombus[] {
  const out: Rhombus[] = [];
  for (const hex of openHexes.values()) {
    const c = hexToRel(hex.q, hex.r, hexSize);
    for (let sector = 0; sector < 3; sector++) {
      const s = sector * 2;
      const sNext = s + 1;
      const v0 = hexVertex(hex.q, hex.r, s, hexSize);
      const v1 = hexVertex(hex.q, hex.r, sNext, hexSize);
      const v2 = hexVertex(hex.q, hex.r, (s + 2) % 6, hexSize);

      out.push({
        tris: [
          { q: hex.q, r: hex.r, s },
          { q: hex.q, r: hex.r, s: sNext },
        ],
        center: { x: (c.x + v1.x) * 0.5, y: (c.y + v1.y) * 0.5 },
        verts: [c, v0, v1, v2],
      });
    }
  }
  return out;
}

export function findLocalRhombusVerts(
  relX: number,
  relY: number,
  hexSize = HEX_SIZE,
): [Point2D, Point2D, Point2D, Point2D] | null {
  const base = relToHexRound(relX, relY, hexSize);
  const c = hexToRel(base.q, base.r, hexSize);
  let bestVerts: [Point2D, Point2D, Point2D, Point2D] | null = null;
  let bestDist = Infinity;

  for (let sector = 0; sector < 3; sector++) {
    const s = sector * 2;
    const sNext = s + 1;
    const v0 = hexVertex(base.q, base.r, s, hexSize);
    const v1 = hexVertex(base.q, base.r, sNext, hexSize);
    const v2 = hexVertex(base.q, base.r, (s + 2) % 6, hexSize);
    const dIn = Math.hypot((c.x + v1.x) * 0.5 - relX, (c.y + v1.y) * 0.5 - relY);
    if (dIn < bestDist) {
      bestDist = dIn;
      bestVerts = [c, v0, v1, v2];
    }
  }
  return bestVerts;
}

export function coreHexRadius(level: number): number {
  if (level <= 1) return 1;
  return 2;
}

export function hqZoneRadius(level: number, balance: BalanceConfig = DEFAULT_BALANCE): number {
  if (level <= 1) return balance.world.zone_base_radius;
  return balance.world.zone_lv2_radius ?? 145;
}

export function beaconExtRadius(_level: number, balance: BalanceConfig = DEFAULT_BALANCE): number {
  const hexSize = balance.world.hex_size ?? HEX_SIZE;
  return getNodeHexRadius(balance) * hexSize * SQRT3;
}

export function beaconExtensionCenter(
  relX: number,
  relY: number,
  _extR?: number,
): Point2D {
  return { x: relX, y: relY };
}
