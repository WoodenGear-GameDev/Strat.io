import { getBuildingConfigByKind, getBuildingRadius, getNodeHexRadius } from "../balance.ts";
import {
  HEX_EDGE_DIRS,
  beaconExtRadius,
  beaconExtensionCenter,
  findLocalRhombusVerts,
  getHexSize,
  hexKey,
  hexToRelInto,
  insertHexDisk,
  isLargeBuilding,
  relToHexRound,
  type ClientGameState,
  type VisionCircle,
} from "../state.ts";
import {
  drawHexPolygon,
  drawRhombusPoly,
  isPointInVision,
  type ZonePosition,
} from "./primitives.ts";

const overlayPosScratch = { x: 0, y: 0 };

export function drawOverlays(
  ctx: CanvasRenderingContext2D,
  state: ClientGameState,
  zonePositions: Map<number, ZonePosition>,
  visionCircles: VisionCircle[],
  alpha = 1,
): void {
  // Unified trajectory & building-focus indicator (amber for selected drone squad, blue for base)
  if (state.playerId !== null) {
    const resolveFocusBuilding = (
      bid: number | null | undefined,
    ): { x: number; y: number; r: number } | null => {
      if (!bid) return null;
      const b = state.buildings.get(bid);
      if (b && b.hp > 0) {
        const z = zonePositions.get(b.ownerId);
        if (z) {
          return {
            x: z.x + b.relX,
            y: z.y + b.relY,
            r: getBuildingRadius(state.balance, b.kind),
          };
        }
      }
      const a = state.attractors.find((att) => att.id === bid && att.hp > 0);
      if (a) return { x: a.x, y: a.y, r: a.radius };
      return null;
    };

    const drawFocusReticle = (x: number, y: number, r: number, stroke: string, fill: string) => {
      const hr = r + 7;
      ctx.save();
      ctx.fillStyle = fill;
      ctx.strokeStyle = stroke;
      ctx.lineWidth = 2.4;
      ctx.beginPath();
      ctx.arc(x, y, hr, 0, Math.PI * 2);
      ctx.fill();
      ctx.stroke();
      // 4 crisp target ticks around the focused building
      const tickIn = hr - 4;
      const tickOut = hr + 6;
      ctx.lineWidth = 2.2;
      ctx.beginPath();
      for (let k = 0; k < 4; k++) {
        const ang = (Math.PI / 2) * k + Math.PI / 4;
        ctx.moveTo(x + Math.cos(ang) * tickIn, y + Math.sin(ang) * tickIn);
        ctx.lineTo(x + Math.cos(ang) * tickOut, y + Math.sin(ang) * tickOut);
      }
      ctx.stroke();
      ctx.restore();
    };

    // 1. Always show Drone target ONLY when drones genuinely have an active target and are flying/attacking it
    const droneOrder = state.squadOrders.get(1);
    if (droneOrder) {
      let sx = 0;
      let sy = 0;
      let cnt = 0;
      let anyEnRoute = false;
      const focused = resolveFocusBuilding(droneOrder.focusBuildingId);
      const tx = focused ? focused.x : droneOrder.x;
      const ty = focused ? focused.y : droneOrder.y;
      for (const u of state.units.values()) {
        if (u.ownerId === state.playerId && u.squad > 0) {
          const pos = state.getUnitRenderPos(u.id, alpha, overlayPosScratch);
          const ux = pos ? pos.x : u.x;
          const uy = pos ? pos.y : u.y;
          sx += ux;
          sy += uy;
          cnt += 1;
          if (!anyEnRoute && Math.hypot(ux - tx, uy - ty) > 48) {
            anyEnRoute = true;
          }
        }
      }
      if (cnt > 0 && (focused !== null || anyEnRoute)) {
        const cx = sx / cnt;
        const cy = sy / cnt;
        ctx.save();
        ctx.strokeStyle = "rgba(232, 197, 132, 0.78)";
        ctx.lineWidth = 1.8;
        ctx.setLineDash([6, 6]);
        ctx.beginPath();
        tracePolarPath(ctx, cx, cy, tx, ty);
        ctx.stroke();
        ctx.setLineDash([]);
        if (!focused) {
          ctx.beginPath();
          ctx.arc(tx, ty, 9, 0, Math.PI * 2);
          ctx.stroke();
        }
        ctx.restore();
        if (focused) {
          drawFocusReticle(
            focused.x,
            focused.y,
            focused.r,
            "rgba(232, 197, 132, 0.95)",
            "rgba(232, 197, 132, 0.14)",
          );
        }
      }
    }

    // 2. Always show Base target ONLY when base is actively moving (has Engine & not arrived) or focusing a live building
    const ownZone = zonePositions.get(state.playerId);
    const baseFocus = resolveFocusBuilding(state.baseFocusBuildingId);
    if (baseFocus && ownZone) {
      ctx.save();
      ctx.strokeStyle = "rgba(116, 179, 255, 0.82)";
      ctx.lineWidth = 2;
      ctx.setLineDash([6, 6]);
      ctx.beginPath();
      tracePolarPath(ctx, ownZone.x, ownZone.y, baseFocus.x, baseFocus.y);
      ctx.stroke();
      ctx.setLineDash([]);
      ctx.restore();
      drawFocusReticle(
        baseFocus.x,
        baseFocus.y,
        baseFocus.r,
        "rgba(116, 179, 255, 0.95)",
        "rgba(116, 179, 255, 0.16)",
      );
    } else if (state.baseMoveTarget && ownZone) {
      let hasEngine = false;
      for (const b of state.buildings.values()) {
        if (b.ownerId === state.playerId && b.kind === 6 && b.hp > 0) {
          hasEngine = true;
          break;
        }
      }
      if (hasEngine && Math.hypot(ownZone.x - state.baseMoveTarget.x, ownZone.y - state.baseMoveTarget.y) > 18) {
        ctx.save();
        ctx.strokeStyle = "rgba(116, 179, 255, 0.80)";
        ctx.lineWidth = 1.8;
        ctx.setLineDash([6, 6]);
        ctx.beginPath();
        tracePolarPath(ctx, ownZone.x, ownZone.y, state.baseMoveTarget.x, state.baseMoveTarget.y);
        ctx.stroke();
        ctx.setLineDash([]);
        ctx.beginPath();
        ctx.arc(state.baseMoveTarget.x, state.baseMoveTarget.y, 9, 0, Math.PI * 2);
        ctx.stroke();
        ctx.restore();
      }
    }
  }

  if (state.teleportSelectMode && state.playerId !== null) {
    ctx.save();
    ctx.strokeStyle = "rgba(186, 165, 224, 0.36)";
    ctx.lineWidth = 1.5;
    ctx.setLineDash([6, 6]);

    // Base & Node teleport range circles
    const ownZone = zonePositions.get(state.playerId);
    if (ownZone) {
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
      ctx.beginPath();
      ctx.arc(ownZone.x, ownZone.y, ownZone.radius + baseVisionExtra + turretBonus, 0, Math.PI * 2);
      ctx.stroke();

      for (const b of state.buildings.values()) {
        if (b.ownerId === state.playerId && b.kind === 5 && b.hp > 0) {
          ctx.beginPath();
          ctx.arc(ownZone.x + b.relX, ownZone.y + b.relY, beaconExtRadius(b.level, state.balance) + nodeVisionExtra, 0, Math.PI * 2);
          ctx.stroke();
        }
      }
    }

    // One combined teleport range circle per active drone squad (avoids per-drone lag)
    const squadPts = tpSquadPtsBuf;
    for (const list of squadPts.values()) {
      list.length = 0;
    }
    for (const u of state.units.values()) {
      if (u.ownerId !== state.playerId || u.squad === 0) continue;
      const pos = state.getUnitRenderPos(u.id, alpha, overlayPosScratch);
      const x = pos ? pos.x : u.x;
      const y = pos ? pos.y : u.y;
      let list = squadPts.get(u.squad);
      if (!list) {
        list = [];
        squadPts.set(u.squad, list);
      }
      list.push({ x, y });
    }
    for (const pts of squadPts.values()) {
      if (pts.length === 0) continue;
      let sx = 0;
      let sy = 0;
      for (const p of pts) {
        sx += p.x;
        sy += p.y;
      }
      const cx = sx / pts.length;
      const cy = sy / pts.length;
      let maxSpread = 0;
      for (const p of pts) {
        const d = Math.hypot(p.x - cx, p.y - cy);
        if (d > maxSpread) maxSpread = d;
      }
      const unitVisionRadius = state.balance.world.unit_vision_radius ?? 290;
      ctx.beginPath();
      ctx.arc(cx, cy, unitVisionRadius + Math.min(120, maxSpread * 0.5), 0, Math.PI * 2);
      ctx.stroke();
    }

    ctx.restore();
  }

  // Active teleport charge telegraphs
  if (state.teleports.length > 0) {
    for (const tp of state.teleports) {
      const isOwn = tp.ownerId === state.playerId;
      const srcZone = zonePositions.get(tp.ownerId);
      const srcVisible =
        srcZone !== undefined && (isOwn || isPointInVision(srcZone.x, srcZone.y, visionCircles));
      const dstVisible = isOwn || isPointInVision(tp.targetX, tp.targetY, visionCircles);
      if (!srcVisible && !dstVisible) continue;

      const chargeSec = Math.max(0.2, state.balance.world.teleport_charge_sec ?? 1.05);
      const progress = Math.max(
        0,
        Math.min(1, tp.progressU8 / 255 + state.snapElapsedSec / chargeSec),
      );
      const radius = srcZone?.radius ?? state.balance.world.zone_base_radius;
      const strokeColor = isOwn ? "#baa5e0" : "#ff8a80";
      const fillColor = isOwn ? "rgba(186, 165, 224, 0.14)" : "rgba(255, 138, 128, 0.14)";
      const startAng = -Math.PI / 2;
      const endAng = startAng + progress * Math.PI * 2;

      ctx.save();
      if (srcVisible && srcZone) {
        ctx.strokeStyle = isOwn ? "rgba(186, 165, 224, 0.35)" : "rgba(255, 138, 128, 0.35)";
        ctx.lineWidth = 4;
        ctx.beginPath();
        ctx.arc(srcZone.x, srcZone.y, srcZone.radius + 8, 0, Math.PI * 2);
        ctx.stroke();

        ctx.strokeStyle = strokeColor;
        ctx.lineWidth = 4.5;
        ctx.beginPath();
        ctx.arc(srcZone.x, srcZone.y, srcZone.radius + 8, startAng, endAng);
        ctx.stroke();
      }

      if (srcVisible && dstVisible && srcZone) {
        ctx.strokeStyle = isOwn ? "rgba(186, 165, 224, 0.32)" : "rgba(255, 138, 128, 0.32)";
        ctx.lineWidth = 1.6;
        ctx.setLineDash([8, 6]);
        ctx.beginPath();
        ctx.moveTo(srcZone.x, srcZone.y);
        ctx.lineTo(tp.targetX, tp.targetY);
        ctx.stroke();
        ctx.setLineDash([]);
      }

      if (dstVisible) {
        ctx.fillStyle = fillColor;
        ctx.strokeStyle = isOwn ? "rgba(186, 165, 224, 0.55)" : "rgba(255, 138, 128, 0.55)";
        ctx.lineWidth = 2;
        ctx.setLineDash([8, 6]);
        ctx.beginPath();
        ctx.arc(tp.targetX, tp.targetY, radius, 0, Math.PI * 2);
        ctx.fill();
        ctx.stroke();
        ctx.setLineDash([]);

        ctx.strokeStyle = strokeColor;
        ctx.lineWidth = 4;
        ctx.beginPath();
        ctx.arc(tp.targetX, tp.targetY, radius + 4, startAng, endAng);
        ctx.stroke();
      }
      ctx.restore();
    }
  }

  const tpTarget =
    state.pendingTeleport ??
    (state.hasPointerHover ? { x: state.hoverWorldX, y: state.hoverWorldY } : null);
  if (state.teleportSelectMode && tpTarget && state.playerId !== null) {
    const zone = zonePositions.get(state.playerId);
    if (zone) {
      const tx = tpTarget.x;
      const ty = tpTarget.y;
      const r = Math.hypot(tx, ty);
      const cost = state.computeTeleportCost(tx, ty);
      const minR = state.minRadiusForHq(state.getHqLevel(), zone.radius);
      const maxMapR = Math.max(0, state.mapRadius - zone.radius);
      const inVision = isPointInVision(tx, ty, visionCircles);
      let valid = inVision && r >= minR && r <= maxMapR && state.energy >= cost;
      if (valid) {
        const zoneClearance = state.balance.world.teleport_zone_clearance;
        for (const [pid, other] of zonePositions) {
          if (pid === state.playerId) continue;
          if (Math.hypot(tx - other.x, ty - other.y) < zone.radius + other.radius + zoneClearance) {
            valid = false;
            break;
          }
        }
      }
      if (valid) {
        const nodeClearance = state.balance.world.teleport_node_clearance ?? 50;
        for (const b of state.buildings.values()) {
          if (b.ownerId === state.playerId || b.kind !== 5 || b.hp <= 0) continue;
          const other = zonePositions.get(b.ownerId);
          if (!other) continue;
          const beaconSubR = beaconExtRadius(b.level, state.balance);
          const ext = beaconExtensionCenter(b.relX, b.relY, beaconSubR);
          if (
            Math.hypot(tx - (other.x + ext.x), ty - (other.y + ext.y)) <
            zone.radius + beaconSubR + nodeClearance
          ) {
            valid = false;
            break;
          }
        }
      }

      ctx.fillStyle = valid ? "rgba(186, 165, 224, 0.18)" : "rgba(242, 139, 130, 0.18)";
      ctx.strokeStyle = valid ? "#baa5e0" : "#f28b82";
      ctx.lineWidth = 2;
      ctx.setLineDash([8, 6]);
      ctx.beginPath();
      ctx.arc(tx, ty, zone.radius, 0, Math.PI * 2);
      ctx.fill();
      ctx.stroke();
      ctx.setLineDash([]);

      ctx.fillStyle = valid ? "#e3e5e8" : "#f2b8b5";
      ctx.font = "700 14px system-ui, sans-serif";
      ctx.textAlign = "center";
      ctx.fillText(inVision ? `Гиперпрыжок: ${cost}⚡` : "Вне взора дронов", tx, ty - 8);
    }
    return;
  }

  if (state.actionMode !== null && state.playerId !== null) {
    // Action-mode building highlight is rendered on the top-most layer in drawBuildingHighlights
    return;
  }

  if (state.buildKind !== null && state.playerId !== null) {
    const zone = zonePositions.get(state.playerId);
    const cfg = getBuildingConfigByKind(state.balance, state.buildKind);
    if (!zone || !cfg) return;

    if (!state.hasPointerHover) return;
    const rawRelX = state.hoverWorldX - zone.x;
    const rawRelY = state.hoverWorldY - zone.y;
    const preview = state.resolveBuildPreview(
      state.buildKind,
      rawRelX,
      rawRelY,
      false,
    );
    if (!preview) return;

    const previewFill = preview.valid
      ? "rgba(129, 201, 149, 0.34)"
      : "rgba(242, 139, 130, 0.28)";
    const previewStroke = preview.valid ? "#81c995" : "#f28b82";

    // If placing a Beacon, draw contour of newly opened large hexes first
    if (state.buildKind === 5) {
      drawBeaconNewHexContour(ctx, state, zone, preview.centerRel, preview.valid);
    }

    const hexSize = getHexSize(state.balance);
    // Highlight exact hex (large) or rhombus (2 triangles for small)
    if (preview.isLarge || !preview.rhombusVerts) {
      drawHexPolygon(
        ctx,
        zone.x + preview.centerRel.x,
        zone.y + preview.centerRel.y,
        hexSize - 0.8,
        previewFill,
        previewStroke,
        2.2,
      );
    } else {
      drawRhombusPoly(
        ctx,
        zone.x,
        zone.y,
        preview.centerRel.x,
        preview.centerRel.y,
        preview.rhombusVerts,
        0.95,
        previewFill,
        previewStroke,
        2.2,
      );
    }

    const previewX = zone.x + preview.centerRel.x;
    const previewY = zone.y + preview.centerRel.y;

    const range = cfg.levels[0]?.range ?? 0;
    if (range > 0) {
      ctx.strokeStyle = "rgba(168, 199, 250, 0.34)";
      ctx.lineWidth = 1.5;
      ctx.setLineDash([6, 6]);
      ctx.beginPath();
      ctx.arc(previewX, previewY, range, 0, Math.PI * 2);
      ctx.stroke();
      ctx.setLineDash([]);
    }
  }
}

const tpSquadPtsBuf = new Map<number, Array<{ x: number; y: number }>>();
const beaconCandidateHexesBuf = new Map<string, { q: number; r: number }>();
const beaconNewHexesBuf = new Map<string, { q: number; r: number }>();

function drawBeaconNewHexContour(
  ctx: CanvasRenderingContext2D,
  state: ClientGameState,
  zone: { x: number; y: number },
  centerRel: { x: number; y: number },
  valid: boolean,
): void {
  const hexSize = getHexSize(state.balance);
  const openLarge = state.getOpenLargeHexes();
  const nodeHexR = getNodeHexRadius(state.balance);
  const candidateHexes = beaconCandidateHexesBuf;
  candidateHexes.clear();
  const base = relToHexRound(centerRel.x, centerRel.y, hexSize);
  insertHexDisk(base.q, base.r, nodeHexR, candidateHexes);

  const newHexes = beaconNewHexesBuf;
  newHexes.clear();
  for (const [key, hex] of candidateHexes) {
    if (!openLarge.has(key)) {
      newHexes.set(key, hex);
    }
  }

  if (newHexes.size === 0) return;

  const cellFill = valid ? "rgba(168, 199, 250, 0.08)" : "rgba(242, 139, 130, 0.06)";
  const cellStroke = valid ? "rgba(168, 199, 250, 0.22)" : "rgba(242, 139, 130, 0.18)";
  for (const hex of newHexes.values()) {
    const p = hexToRelInto(hex.q, hex.r, hexSize, overlayPosScratch);
    drawHexPolygon(ctx, zone.x + p.x, zone.y + p.y, hexSize, cellFill, cellStroke, 1);
  }

  ctx.save();
  ctx.strokeStyle = valid ? "rgba(168, 199, 250, 0.85)" : "rgba(242, 139, 130, 0.55)";
  ctx.lineWidth = 2;
  ctx.setLineDash([6, 4]);
  ctx.beginPath();
  for (const hex of newHexes.values()) {
    const p = hexToRelInto(hex.q, hex.r, hexSize, overlayPosScratch);
    const cx = zone.x + p.x;
    const cy = zone.y + p.y;
    for (let i = 0; i < 6; i++) {
      const [dq, dr] = HEX_EDGE_DIRS[i];
      if (newHexes.has(hexKey(hex.q + dq, hex.r + dr))) continue;
      const a0 = (Math.PI / 3) * i - Math.PI / 6;
      const a1 = (Math.PI / 3) * (i + 1) - Math.PI / 6;
      ctx.moveTo(cx + Math.cos(a0) * hexSize, cy + Math.sin(a0) * hexSize);
      ctx.lineTo(cx + Math.cos(a1) * hexSize, cy + Math.sin(a1) * hexSize);
    }
  }
  ctx.stroke();
  ctx.restore();
}

function tracePolarPath(
  ctx: CanvasRenderingContext2D,
  x0: number,
  y0: number,
  x1: number,
  y1: number,
): void {
  ctx.moveTo(x0, y0);
  const dist = Math.hypot(x1 - x0, y1 - y0);
  const r0 = Math.hypot(x0, y0);
  const r1 = Math.hypot(x1, y1);
  if (dist >= 140 && r0 >= 90 && r1 >= 90) {
    const t0 = Math.atan2(y0, x0);
    const t1 = Math.atan2(y1, x1);
    let dtheta = t1 - t0;
    while (dtheta > Math.PI) dtheta -= Math.PI * 2;
    while (dtheta < -Math.PI) dtheta += Math.PI * 2;
    if (Math.abs(dtheta) >= 0.04) {
      const steps = 18;
      for (let s = 1; s <= steps; s++) {
        const t = s / steps;
        const r = r0 + (r1 - r0) * t;
        const th = t0 + dtheta * t;
        ctx.lineTo(Math.cos(th) * r, Math.sin(th) * r);
      }
      return;
    }
  }
  ctx.lineTo(x1, y1);
}

/**
 * Renders building selection & action-mode hover highlights on the very top world layer
 * using exact building geometry (hexagon for large modules, rhombus for generators).
 */
export function drawBuildingHighlights(
  ctx: CanvasRenderingContext2D,
  state: ClientGameState,
  zonePositions: Map<number, ZonePosition>,
  now: number,
): void {
  if (state.playerId === null) return;
  const ownZone = zonePositions.get(state.playerId);
  if (!ownZone) return;
  const hexSize = getHexSize(state.balance);

  // HQ upgrade-ready pulsing golden hex rendered above all neighboring buildings
  if (state.canUpgradeHq()) {
    const hq = state.getHqBuilding();
    if (hq && hq.hp > 0) {
      const pulse = 0.55 + 0.45 * Math.sin(now * 0.008);
      drawHexPolygon(
        ctx,
        ownZone.x + hq.relX,
        ownZone.y + hq.relY,
        hexSize + 1.5 + pulse * 2.5,
        undefined,
        `rgba(255, 209, 102, ${(0.55 + 0.4 * pulse).toFixed(2)})`,
        2.8,
      );
    }
  }

  const drawShapeOutline = (
    b: { kind: number; relX: number; relY: number },
    stroke: string,
    fill: string | undefined,
    lineWidth: number,
  ) => {
    const bx = ownZone.x + b.relX;
    const by = ownZone.y + b.relY;
    const rhVerts = !isLargeBuilding(b.kind) ? findLocalRhombusVerts(b.relX, b.relY, hexSize) : null;
    if (isLargeBuilding(b.kind) || !rhVerts) {
      drawHexPolygon(ctx, bx, by, hexSize - 0.5, fill, stroke, lineWidth);
    } else {
      drawRhombusPoly(ctx, ownZone.x, ownZone.y, b.relX, b.relY, rhVerts, 0.96, fill, stroke, lineWidth);
    }
  };

  if (state.selectedBuildingId !== null) {
    const sel = state.buildings.get(state.selectedBuildingId);
    if (sel && sel.ownerId === state.playerId && sel.hp > 0) {
      drawShapeOutline(sel, "#e8c584", "rgba(232, 197, 132, 0.10)", 2.6);
    }
  }

  if (state.actionMode !== null && state.hasPointerHover) {
    const hoveredId = state.hitTestOwnBuilding(
      ownZone,
      state.hoverWorldX,
      state.hoverWorldY,
      false,
    );
    if (hoveredId !== null) {
      const hovered = state.buildings.get(hoveredId);
      if (hovered && hovered.hp > 0) {
        let strokeColor: string | null = null;
        let fillColor: string | undefined;
        if (state.actionMode === "sell") {
          if (hovered.kind !== 0) {
            strokeColor = "#ff7a92";
            fillColor = "rgba(255, 122, 146, 0.16)";
          }
        } else if (state.actionMode === "repair") {
          if (hovered.hp < hovered.maxHp && hovered.repairDs === 0) {
            const perHp = state.balance.world.repair_energy_per_hp ?? 0.35;
            if (state.energy >= perHp) {
              strokeColor = "#81c995";
              fillColor = "rgba(129, 201, 149, 0.16)";
            } else {
              strokeColor = "#f28b82";
              fillColor = "rgba(242, 139, 130, 0.16)";
            }
          }
        } else {
          strokeColor = "#34e5b5";
          fillColor = "rgba(52, 229, 181, 0.16)";
        }
        if (strokeColor) {
          drawShapeOutline(hovered, strokeColor, fillColor, 2.8);
        }
      }
    }
  }
}
