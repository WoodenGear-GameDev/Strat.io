/**
 * Отрисовка дронов 3 типов (Рейдер, Стрелок, Титан), полосок HP, полярной дуги маршрута
 * и ретикла `SquadTarget` в PixiJS v8.
 */
import type { Graphics } from "pixi.js";
import { playerColorHex } from "./palette";
import type { DroneView } from "./types";

const RAIDER_RADIUS = 8.5;
const SHOOTER_RADIUS = 9.5;
const TITAN_RADIUS = 14.0;

/** Рисует полярную дугу маршрута от базы к `SquadTarget` и ретикл в конечной точке. */
export function drawSquadArcAndReticle(graphics: Graphics, arcPoints: Float32Array): void {
  graphics.clear();
  if (arcPoints.length < 4) {
    return;
  }

  for (let i = 0; i + 3 < arcPoints.length; i += 4) {
    graphics
      .moveTo(arcPoints[i], arcPoints[i + 1])
      .lineTo(arcPoints[i + 2], arcPoints[i + 3])
      .stroke({ width: 2, color: 0x38bdf8, alpha: 0.55 });
  }

  const tx = arcPoints[arcPoints.length - 2];
  const ty = arcPoints[arcPoints.length - 1];
  graphics
    .circle(tx, ty, 18)
    .stroke({ width: 2, color: 0x38bdf8, alpha: 0.85 })
    .moveTo(tx - 24, ty)
    .lineTo(tx - 10, ty)
    .moveTo(tx + 10, ty)
    .lineTo(tx + 24, ty)
    .moveTo(tx, ty - 24)
    .lineTo(tx, ty - 10)
    .moveTo(tx, ty + 10)
    .lineTo(tx, ty + 24)
    .stroke({ width: 2, color: 0x38bdf8, alpha: 0.85 });
}

/** Рисует всех живых дронов из типизированного массива `DroneView[]`. */
export function drawDrones(
  graphics: Graphics,
  drones: ReadonlyArray<DroneView>,
  meleeOffsets: Map<number, [number, number]>,
): void {
  graphics.clear();

  for (const d of drones) {
    const pulse = meleeOffsets.get(d.id);
    const x = d.x + (pulse ? pulse[0] : 0);
    const y = d.y + (pulse ? pulse[1] : 0);
    const fill = playerColorHex(d.color_id);
    const stroke = d.is_mine ? 0xffffff : 0x0f172a;

    if (d.kind === 0) {
      drawPolygon(graphics, x, y, RAIDER_RADIUS, 3, -Math.PI / 2, fill, stroke);
    } else if (d.kind === 1) {
      drawPolygon(graphics, x, y, SHOOTER_RADIUS, 4, 0, fill, stroke);
    } else {
      drawPolygon(graphics, x, y, TITAN_RADIUS, 6, 0, fill, stroke);
    }

    if (d.hp_ratio < 0.995) {
      const barW = d.kind === 2 ? 26 : 18;
      const barY = y - (d.kind === 2 ? TITAN_RADIUS : SHOOTER_RADIUS) - 7;
      graphics
        .rect(x - barW * 0.5, barY, barW, 3)
        .fill({ color: 0x0f172a, alpha: 0.8 })
        .rect(x - barW * 0.5, barY, barW * Math.max(0, d.hp_ratio), 3)
        .fill({ color: d.hp_ratio > 0.4 ? 0x22c55e : 0xef4444, alpha: 0.95 });
    }
  }
}

function drawPolygon(
  graphics: Graphics,
  cx: number,
  cy: number,
  r: number,
  sides: number,
  angleOffset: number,
  fill: number,
  stroke: number,
): void {
  const poly: number[] = [];
  for (let s = 0; s < sides; s += 1) {
    const a = angleOffset + (s * Math.PI * 2) / sides;
    poly.push(cx + Math.cos(a) * r, cy + Math.sin(a) * r);
  }
  graphics
    .poly(poly)
    .fill({ color: fill, alpha: 0.92 })
    .stroke({ width: 1.5, color: stroke });
}
