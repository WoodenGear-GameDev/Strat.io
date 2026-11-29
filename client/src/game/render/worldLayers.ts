import {
  HEX_EDGE_DIRS,
  getHexSize,
  hexKey,
  hexToRelInto,
  hexVertex,
  isLargeBuilding,
  triKey,
  type ClientGameState,
  type VisionCircle,
} from "../state/index.ts";
import { drawHexPolygon, isCircleInVision, type ZonePosition } from "./primitives.ts";

export function drawGrid(
  ctx: CanvasRenderingContext2D,
  camX: number,
  camY: number,
  zoom: number,
  width: number,
  height: number,
  mapRadius: number,
): void {
  const step = 100;
  const halfW = width / (2 * zoom);
  const halfH = height / (2 * zoom);

  const minX = Math.max(-mapRadius, Math.floor((camX - halfW) / step) * step);
  const maxX = Math.min(mapRadius, Math.ceil((camX + halfW) / step) * step);
  const minY = Math.max(-mapRadius, Math.floor((camY - halfH) / step) * step);
  const maxY = Math.min(mapRadius, Math.ceil((camY + halfH) / step) * step);

  ctx.strokeStyle = "#1a1d23";
  ctx.lineWidth = 1;
  ctx.beginPath();
  for (let x = minX; x <= maxX; x += step) {
    ctx.moveTo(x, minY);
    ctx.lineTo(x, maxY);
  }
  for (let y = minY; y <= maxY; y += step) {
    ctx.moveTo(minX, y);
    ctx.lineTo(maxX, y);
  }
  ctx.stroke();
}

export function drawArenaBorder(ctx: CanvasRenderingContext2D, mapRadius: number): void {
  ctx.strokeStyle = "#c95b62";
  ctx.lineWidth = 5;
  ctx.beginPath();
  ctx.arc(0, 0, mapRadius, 0, Math.PI * 2);
  ctx.stroke();
}

export function drawCoreAndRings(ctx: CanvasRenderingContext2D, state: ClientGameState): void {
  const ring1R = state.balance.world.ring1_radius;
  const ring2R = state.balance.world.ring2_radius;

  // Center Ring 1 soft starter tint
  ctx.fillStyle = "rgba(129, 201, 149, 0.035)";
  ctx.beginPath();
  ctx.arc(0, 0, ring1R, 0, Math.PI * 2);
  ctx.fill();

  // Subtle equilibrium radius ring for own player
  if (state.playerId !== null) {
    const rEq = state.rEq;
    ctx.strokeStyle = "rgba(168, 199, 250, 0.14)";
    ctx.lineWidth = 1.5;
    ctx.setLineDash([12, 12]);
    ctx.beginPath();
    ctx.arc(0, 0, rEq, 0, Math.PI * 2);
    ctx.stroke();
    ctx.setLineDash([]);
  }

  // Ring boundaries: Ring 1 (center 0..ring1R), Ring 2 (ring1R..ring2R), Ring 3 (outer ring2R..mapR)
  ctx.strokeStyle = "rgba(129, 201, 149, 0.24)";
  ctx.lineWidth = 2;
  ctx.setLineDash([16, 12]);
  ctx.beginPath();
  ctx.arc(0, 0, ring1R, 0, Math.PI * 2);
  ctx.stroke();

  ctx.strokeStyle = "rgba(186, 165, 224, 0.28)";
  ctx.beginPath();
  ctx.arc(0, 0, ring2R, 0, Math.PI * 2);
  ctx.stroke();
  ctx.setLineDash([]);

  // Ring labels
  ctx.fillStyle = "rgba(194, 199, 207, 0.44)";
  ctx.font = "600 13px system-ui, sans-serif";
  ctx.textAlign = "center";
  ctx.fillText("Кольцо 1 · Старт (Ядро 1 / Ульи)", 0, -(ring1R - 22));
  ctx.fillText("Кольцо 2 · Мидгейм (Ядро 2)", 0, -(ring2R - 22));
  ctx.fillText("Кольцо 3 · Эндгейм (Ядро 3+ / Узлы)", 0, -(state.mapRadius - 36));
}

const ownersWithVisibleBuildingsBuf = new Set<number>();
const hexPosScratch = { x: 0, y: 0 };
const worldUnitPosScratch = { x: 0, y: 0 };

export function drawZones(
  ctx: CanvasRenderingContext2D,
  state: ClientGameState,
  positions: Map<number, ZonePosition>,
  visionCircles: VisionCircle[],
  now: number,
): void {
  // Precompute which owners currently have at least one visible building
  const ownersWithVisibleBuildings = ownersWithVisibleBuildingsBuf;
  ownersWithVisibleBuildings.clear();
  for (const b of state.buildings.values()) {
    if (b.hp <= 0) continue;
    const zPos = positions.get(b.ownerId);
    if (!zPos) continue;
    if (b.ownerId === state.playerId || isCircleInVision(zPos.x + b.relX, zPos.y + b.relY, 24, visionCircles)) {
      ownersWithVisibleBuildings.add(b.ownerId);
    }
  }

  for (const z of state.zones.values()) {
    const pos = positions.get(z.playerId);
    if (!pos) continue;
    const { x, y } = pos;

    const isOwn = z.playerId === state.playerId;
    const isHive = (z.flags & 16) !== 0;
    if (!isOwn && (!ownersWithVisibleBuildings.has(z.playerId) || !isCircleInVision(x, y, z.radius, visionCircles))) {
      continue;
    }
    const openLarge = state.getOpenLargeHexes(z.playerId);

    const hexSize = getHexSize(state.balance);
    // Fill polygonal territory from open large hexes (no circular zone!)
    ctx.fillStyle = isOwn
      ? "rgba(168, 199, 250, 0.08)"
      : isHive
        ? "rgba(74, 222, 128, 0.10)"
        : "rgba(242, 139, 130, 0.08)";
    for (const hex of openLarge.values()) {
      const p = hexToRelInto(hex.q, hex.r, hexSize, hexPosScratch);
      drawHexPolygon(ctx, x + p.x, y + p.y, hexSize, ctx.fillStyle, undefined, 0);
    }

    // Draw outer hexagonal perimeter (boundary edges only)
    let minTopY = y;
    ctx.strokeStyle = isOwn
      ? "rgba(168, 199, 250, 0.78)"
      : isHive
        ? "rgba(74, 222, 128, 0.82)"
        : "rgba(242, 139, 130, 0.78)";
    ctx.lineWidth = 2.2;
    ctx.beginPath();
    for (const hex of openLarge.values()) {
      const p = hexToRelInto(hex.q, hex.r, hexSize, hexPosScratch);
      const cx = x + p.x;
      const cy = y + p.y;
      minTopY = Math.min(minTopY, cy - hexSize);
      for (let i = 0; i < 6; i++) {
        const [dq, dr] = HEX_EDGE_DIRS[i];
        if (openLarge.has(hexKey(hex.q + dq, hex.r + dr))) continue;
        const a0 = (Math.PI / 3) * i - Math.PI / 6;
        const a1 = (Math.PI / 3) * (i + 1) - Math.PI / 6;
        ctx.moveTo(cx + Math.cos(a0) * hexSize, cy + Math.sin(a0) * hexSize);
        ctx.lineTo(cx + Math.cos(a1) * hexSize, cy + Math.sin(a1) * hexSize);
      }
    }
    ctx.stroke();

    // Circular shield barrier styled like countdown timers (shows remaining shield duration)
    if ((z.flags & 1) !== 0 && z.shieldU8 > 0) {
      const isUpgradeShield = (z.flags & 4) !== 0;
      const totalSec = isUpgradeShield
        ? Math.max(1, state.balance.world.hq_upgrade_shield_sec ?? 15)
        : Math.max(1, state.balance.world.spawn_protection_sec ?? 40);
      const ratio = Math.max(0, Math.min(1, z.shieldU8 / 255 - state.snapElapsedSec / totalSec));
      const shieldR = z.radius + 18;
      const pulse = 0.85 + 0.15 * Math.sin(now * 0.006);
      ctx.save();
      // Subtle barrier dome tint
      ctx.fillStyle = isUpgradeShield
        ? "rgba(232, 197, 132, 0.06)"
        : isOwn
          ? "rgba(168, 199, 250, 0.06)"
          : "rgba(194, 199, 207, 0.06)";
      ctx.beginPath();
      ctx.arc(x, y, shieldR, 0, Math.PI * 2);
      ctx.fill();

      // Timer backing track (matching ruin / repair countdown rings)
      ctx.strokeStyle = "rgba(14, 16, 20, 0.58)";
      ctx.lineWidth = 4.6;
      ctx.beginPath();
      ctx.arc(x, y, shieldR, 0, Math.PI * 2);
      ctx.stroke();

      // Remaining shield countdown arc
      ctx.strokeStyle = isUpgradeShield
        ? `rgba(232, 197, 132, ${(0.9 * pulse).toFixed(2)})`
        : isOwn
          ? `rgba(168, 199, 250, ${(0.9 * pulse).toFixed(2)})`
          : `rgba(210, 216, 224, ${(0.88 * pulse).toFixed(2)})`;
      ctx.lineWidth = 3.2;
      ctx.lineCap = "round";
      ctx.beginPath();
      ctx.arc(x, y, shieldR, -Math.PI / 2, -Math.PI / 2 + Math.PI * 2 * ratio);
      ctx.stroke();

      // Visible green breach ripple on shield contour where green Hive drones pass through the barrier
      if (!isHive) {
        for (const u of state.units.values()) {
          if (!state.isHivePlayer(u.ownerId)) continue;
          const up = state.getUnitRenderPos(u.id, 1, worldUnitPosScratch);
          const ux = up ? up.x : u.x;
          const uy = up ? up.y : u.y;
          const d = Math.hypot(ux - x, uy - y);
          const delta = Math.abs(d - shieldR);
          if (delta <= 44) {
            const strength = 1 - delta / 44;
            const ang = Math.atan2(uy - y, ux - x);
            const rx = x + Math.cos(ang) * shieldR;
            const ry = y + Math.sin(ang) * shieldR;
            const arcSpan = 0.30 + 0.22 * strength;
            ctx.strokeStyle = `rgba(74, 222, 128, ${(0.92 * strength).toFixed(2)})`;
            ctx.lineWidth = 6.2;
            ctx.beginPath();
            ctx.arc(x, y, shieldR, ang - arcSpan, ang + arcSpan);
            ctx.stroke();

            ctx.strokeStyle = `rgba(187, 247, 208, ${(0.88 * strength).toFixed(2)})`;
            ctx.lineWidth = 2.6;
            ctx.beginPath();
            ctx.arc(rx, ry, 10 + (1 - strength) * 16, 0, Math.PI * 2);
            ctx.stroke();
          }
        }
      }
      ctx.restore();
    }

    const name = state.playerNames.get(z.playerId);
    if (name) {
      const prefix = (z.flags & 2) !== 0 ? "👑 " : "";
      ctx.fillStyle = (z.flags & 2) !== 0 ? "#e8c584" : isHive ? "#86efac" : "#e3e5e8";
      ctx.font = "600 13px system-ui, sans-serif";
      ctx.textAlign = "center";
      ctx.fillText(`${prefix}${name}`, x, minTopY - 10);
    }
  }

  // Beacon link lines only for visible bases
  for (const b of state.buildings.values()) {
    if (b.kind !== 5 || b.hp <= 0) continue;
    const zone = positions.get(b.ownerId);
    if (!zone) continue;
    const isOwn = b.ownerId === state.playerId;
    if (!isOwn && !isCircleInVision(zone.x + b.relX, zone.y + b.relY, 24, visionCircles)) {
      continue;
    }

    const myDist = Math.hypot(b.relX, b.relY);
    let parentX = 0;
    let parentY = 0;
    let bestDist = Infinity;
    for (const ob of state.buildings.values()) {
      if (ob.ownerId !== b.ownerId || ob.kind !== 5 || ob.hp <= 0 || ob.id === b.id) continue;
      if (Math.hypot(ob.relX, ob.relY) >= myDist) continue;
      const d = Math.hypot(b.relX - ob.relX, b.relY - ob.relY);
      if (d < bestDist) {
        bestDist = d;
        parentX = ob.relX;
        parentY = ob.relY;
      }
    }
    if (myDist < bestDist) {
      parentX = 0;
      parentY = 0;
    }
    const ownerZone = state.zones.get(b.ownerId);
    const isHive = ownerZone !== undefined && (ownerZone.flags & 16) !== 0;
    ctx.strokeStyle = isOwn
      ? "rgba(168, 199, 250, 0.26)"
      : isHive
        ? "rgba(74, 222, 128, 0.30)"
        : "rgba(242, 139, 130, 0.26)";
    ctx.lineWidth = 1.6;
    ctx.beginPath();
    ctx.moveTo(zone.x + parentX, zone.y + parentY);
    ctx.lineTo(zone.x + b.relX, zone.y + b.relY);
    ctx.stroke();
  }
}

export function drawOwnHexGrid(
  ctx: CanvasRenderingContext2D,
  state: ClientGameState,
  zonePositions: Map<number, ZonePosition>,
): void {
  if (state.playerId === null) return;
  const zone = zonePositions.get(state.playerId);
  if (!zone) return;

  const hexSize = getHexSize(state.balance);
  const openLarge = state.getOpenLargeHexes();
  const occupiedTris = state.getOccupiedTris(state.playerId);
  const buildKind = state.interaction.kind === "build" ? state.interaction.buildKind : null;

  if (buildKind === null) {
    for (const hex of openLarge.values()) {
      const pos = hexToRelInto(hex.q, hex.r, hexSize, hexPosScratch);
      drawHexPolygon(
        ctx,
        zone.x + pos.x,
        zone.y + pos.y,
        hexSize,
        undefined,
        "rgba(168, 199, 250, 0.11)",
        1,
      );
    }
    return;
  }

  if (isLargeBuilding(buildKind)) {
    for (const hex of openLarge.values()) {
      const pos = hexToRelInto(hex.q, hex.r, hexSize, hexPosScratch);
      const cx = zone.x + pos.x;
      const cy = zone.y + pos.y;
      const anyOccupied = [0, 1, 2, 3, 4, 5].some((s) =>
        occupiedTris.has(triKey(hex.q, hex.r, s)),
      );
      if (!anyOccupied) {
        drawHexPolygon(
          ctx,
          cx,
          cy,
          hexSize - 1,
          "rgba(168, 199, 250, 0.08)",
          "rgba(168, 199, 250, 0.44)",
          1.3,
        );
        ctx.fillStyle = "rgba(168, 199, 250, 0.42)";
        ctx.beginPath();
        ctx.arc(cx, cy, 2.2, 0, Math.PI * 2);
        ctx.fill();
      } else {
        drawHexPolygon(
          ctx,
          cx,
          cy,
          hexSize,
          "rgba(13, 14, 17, 0.24)",
          "rgba(168, 199, 250, 0.12)",
          1,
        );
      }
    }
  } else {
    // Draw the 3 non-overlapping rhombus sectors (0..2) inside each open hex
    for (const hex of openLarge.values()) {
      const c = hexToRelInto(hex.q, hex.r, hexSize, hexPosScratch);
      const cx = zone.x + c.x;
      const cy = zone.y + c.y;
      for (let sector = 0; sector < 3; sector++) {
        const s = sector * 2;
        const sNext = s + 1;
        const v0 = hexVertex(hex.q, hex.r, s);
        const v1 = hexVertex(hex.q, hex.r, sNext);
        const v2 = hexVertex(hex.q, hex.r, (s + 2) % 6);
        const busy =
          occupiedTris.has(triKey(hex.q, hex.r, s)) ||
          occupiedTris.has(triKey(hex.q, hex.r, sNext));
        ctx.beginPath();
        ctx.moveTo(cx, cy);
        ctx.lineTo(zone.x + v0.x, zone.y + v0.y);
        ctx.lineTo(zone.x + v1.x, zone.y + v1.y);
        ctx.lineTo(zone.x + v2.x, zone.y + v2.y);
        ctx.closePath();
        ctx.fillStyle = busy ? "rgba(13, 14, 17, 0.24)" : "rgba(168, 199, 250, 0.06)";
        ctx.fill();
        ctx.strokeStyle = busy ? "rgba(168, 199, 250, 0.09)" : "rgba(168, 199, 250, 0.28)";
        ctx.lineWidth = busy ? 0.8 : 1.05;
        ctx.stroke();
      }
    }
  }
}

export function drawVisionFog(
  ctx: CanvasRenderingContext2D,
  fogCtx: CanvasRenderingContext2D,
  fogCanvas: HTMLCanvasElement,
  width: number,
  height: number,
  camX: number,
  camY: number,
  zoom: number,
  state: ClientGameState,
  visionCircles: VisionCircle[],
): void {
  if (state.playerId === null || visionCircles.length === 0) return;
  fogCtx.globalCompositeOperation = "source-over";
  fogCtx.clearRect(0, 0, width, height);
  fogCtx.fillStyle = "rgba(8, 10, 15, 0.56)";
  fogCtx.fillRect(0, 0, width, height);

  fogCtx.globalCompositeOperation = "destination-out";
  for (let i = 0; i < visionCircles.length; i++) {
    const c = visionCircles[i];
    const sx = (c.x - camX) * zoom + width / 2;
    const sy = (c.y - camY) * zoom + height / 2;
    const sr = c.r * zoom;
    if (sx + sr < 0 || sx - sr > width || sy + sr < 0 || sy - sr > height) {
      continue;
    }
    const grad = fogCtx.createRadialGradient(sx, sy, sr * 0.72, sx, sy, sr);
    grad.addColorStop(0, "rgba(0, 0, 0, 1)");
    grad.addColorStop(1, "rgba(0, 0, 0, 0)");
    fogCtx.fillStyle = grad;
    fogCtx.beginPath();
    fogCtx.arc(sx, sy, sr, 0, Math.PI * 2);
    fogCtx.fill();
  }

  ctx.drawImage(fogCanvas, 0, 0, width, height);
}
