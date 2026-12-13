/**
 * Отрисовка дронов 3 типов в стиле прототипа (истребитель-Рейдер, Стрелок-ромб, Титан-гекс),
 * эффекта перегрева `overheat > 0`, полосок HP и полярной дуги маршрута отряда в PixiJS v8.
 */
import type { Graphics } from "pixi.js";
import type { DroneView } from "./types";

const DRONE_STROKE = 0x090b0e;
const HP_GOOD = 0x81c995;
const HP_LOW = 0xf28b82;

/** Рисует полярные дуги маршрутов: янтарную для отряда и голубую для движения/фокуса базы. */
export function drawRouteArcs(
  graphics: Graphics,
  squadArc: Float32Array,
  baseArc: Float32Array,
): void {
  graphics.clear();
  drawDashedRoute(graphics, baseArc, 0x74b3ff, 0.82);
  drawDashedRoute(graphics, squadArc, 0xe8c584, 0.78);
}

function drawDashedRoute(graphics: Graphics, arcPoints: Float32Array, color: number, alpha: number): void {
  if (arcPoints.length < 4) {
    return;
  }
  for (let i = 0; i + 3 < arcPoints.length; i += 4) {
    graphics.moveTo(arcPoints[i], arcPoints[i + 1]).lineTo(arcPoints[i + 2], arcPoints[i + 3]);
  }
  graphics.stroke({ width: 2, color, alpha });

  const tx = arcPoints[arcPoints.length - 2];
  const ty = arcPoints[arcPoints.length - 1];
  const inner = 7;
  const outer = 16;
  graphics
    .circle(tx, ty, 9)
    .stroke({ width: 2, color, alpha: 0.9 })
    .moveTo(tx - outer, ty - outer)
    .lineTo(tx - inner, ty - inner)
    .moveTo(tx + inner, ty - inner)
    .lineTo(tx + outer, ty - outer)
    .moveTo(tx - outer, ty + outer)
    .lineTo(tx - inner, ty + inner)
    .moveTo(tx + inner, ty + inner)
    .lineTo(tx + outer, ty + outer)
    .stroke({ width: 2, color, alpha: 0.9 });
}

/** Рисует всех живых дронов по готовым данным `DroneView[]` из Rust (`heading`, `overheat`). */
export function drawDrones(
  graphics: Graphics,
  drones: ReadonlyArray<DroneView>,
  meleeOffsets: Map<number, [number, number]>,
  animTime: number,
): void {
  graphics.clear();

  for (const d of drones) {
    const pulse = meleeOffsets.get(d.id);
    const x = d.x + (pulse ? pulse[0] : 0);
    const y = d.y + (pulse ? pulse[1] : 0);

    if (d.overheat > 0) {
      drawOverheat(graphics, x, y, d.kind === 2 ? 22 : 15, d.overheat, animTime);
    }

    if (d.kind === 0) {
      drawRaider(graphics, x, y, d.heading, d.is_mine);
    } else if (d.kind === 1) {
      drawShooter(graphics, x, y, d.is_mine);
    } else {
      drawTitan(graphics, x, y, d.is_mine);
    }

    if (d.hp_ratio < 0.995) {
      const barW = d.kind === 2 ? 28 : 20;
      const barY = y - (d.kind === 2 ? 22 : 16);
      graphics
        .rect(x - barW * 0.5, barY, barW, 3)
        .fill({ color: DRONE_STROKE, alpha: 0.82 })
        .rect(x - barW * 0.5, barY, barW * Math.max(0, d.hp_ratio), 3)
        .fill({ color: d.hp_ratio > 0.4 ? HP_GOOD : HP_LOW, alpha: 0.95 });
    }
  }
}

function drawRaider(g: Graphics, x: number, y: number, heading: number, isMine: boolean): void {
  const cos = Math.cos(heading);
  const sin = Math.sin(heading);
  const px = -sin;
  const py = cos;
  const body = isMine ? 0x69b8ff : 0xff5757;
  const gleam = isMine ? 0xeef7ff : 0xffe6e6;

  // Истребитель-стрелка с вырезом хвоста (нос вперёд по `heading`).
  const hull = [
    x + cos * 11,
    y + sin * 11,
    x - cos * 8.5 + px * 7.8,
    y - sin * 8.5 + py * 7.8,
    x - cos * 4.5,
    y - sin * 4.5,
    x - cos * 8.5 - px * 7.8,
    y - sin * 8.5 - py * 7.8,
  ];
  const inner = [
    x + cos * 5.5,
    y + sin * 5.5,
    x - cos * 3.5 + px * 3,
    y - sin * 3.5 + py * 3,
    x - cos * 3.5 - px * 3,
    y - sin * 3.5 - py * 3,
  ];
  g.poly(hull)
    .fill({ color: body, alpha: 0.96 })
    .stroke({ width: 2.4, color: DRONE_STROKE })
    .poly(inner)
    .fill({ color: gleam, alpha: 0.9 });
}

function drawShooter(g: Graphics, x: number, y: number, isMine: boolean): void {
  const body = isMine ? 0x5ce68a : 0xff9248;
  const core = isMine ? 0xeafff2 : 0xfff1e6;
  drawPolygon(g, x, y, 11.5, 4, 0, body, 2.4);
  drawPolygon(g, x, y, 4.8, 4, 0, core, 0);
}

function drawTitan(g: Graphics, x: number, y: number, isMine: boolean): void {
  const body = isMine ? 0xffd166 : 0xff6b4a;
  const core = isMine ? 0xfff3cc : 0xffd6cc;
  drawPolygon(g, x, y, 16.5, 6, 0, body, 3.2);
  drawPolygon(g, x, y, 8.2, 6, 0, core, 1.4);
}

function drawOverheat(
  g: Graphics,
  x: number,
  y: number,
  radius: number,
  level: number,
  animTime: number,
): void {
  const pulse = 0.5 + 0.5 * Math.sin(animTime * 9.0);
  g.circle(x, y, radius + pulse * 2.5).stroke({
    width: 1.8,
    color: level >= 2 ? 0xff4d4d : 0xff9f43,
    alpha: 0.45 + pulse * 0.35,
  });
  const sparks = Math.min(4, 1 + level);
  for (let i = 0; i < sparks; i += 1) {
    const a = animTime * 4.5 + (i * Math.PI * 2) / sparks;
    g.circle(x + Math.cos(a) * (radius + 2), y + Math.sin(a) * (radius + 2), 2.2).fill({
      color: 0xffd166,
      alpha: 0.9,
    });
  }
}

function drawPolygon(
  g: Graphics,
  cx: number,
  cy: number,
  r: number,
  sides: number,
  angleOffset: number,
  fill: number,
  strokeWidth: number,
): void {
  const poly: number[] = [];
  for (let s = 0; s < sides; s += 1) {
    const a = angleOffset + (s * Math.PI * 2) / sides;
    poly.push(cx + Math.cos(a) * r, cy + Math.sin(a) * r);
  }
  g.poly(poly).fill({ color: fill, alpha: 0.96 });
  if (strokeWidth > 0) {
    g.stroke({ width: strokeWidth, color: DRONE_STROKE });
  }
}
