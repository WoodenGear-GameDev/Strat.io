/**
 * Отрисовка дронов 3 типов в стиле прототипа (истребитель-Рейдер, Стрелок-ромб, Титан-гекс),
 * эффекта перегрева `overheat > 0`, полосок HP и полярной дуги маршрута отряда в PixiJS v8.
 */
import type { Graphics } from "pixi.js";
import type { DroneView } from "../wasm-pkg/stratio_wasm";
import { getPlayerTheme, type PlayerTheme } from "./palette";
import { drawHpBar, regularPoly } from "./primitives";
import type { SpritePool, TextureCache } from "./sprites";

const DRONE_STROKE = 0x090b0e;
const SHOOTER_SIGHT = 0xfef3c7;
const TITAN_ARMOR_TRIM = 0xe8c584;
const HP_GOOD = 0x81c995;
const HP_LOW = 0xf28b82;

/** Рисует полярные дуги маршрутов: янтарную для отряда и голубую для движения/фокуса базы. */
export function drawRouteArcs(
  graphics: Graphics,
  squadArc: ReadonlyArray<number>,
  baseArc: ReadonlyArray<number>,
): void {
  graphics.clear();
  drawDashedRoute(graphics, baseArc, 0x74b3ff, 0.82);
  drawDashedRoute(graphics, squadArc, 0xe8c584, 0.78);
}

function drawDashedRoute(
  graphics: Graphics,
  arcPoints: ReadonlyArray<number>,
  color: number,
  alpha: number,
): void {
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

/** Рисует всех живых дронов через `SpritePool` + `TextureCache`, а перегрев и HP — в `overlay`. */
export function drawDrones(
  sprites: SpritePool,
  overlay: Graphics,
  textures: TextureCache,
  drones: ReadonlyArray<DroneView>,
  meleeOffsets: Map<number, [number, number]>,
  animTime: number,
): void {
  sprites.beginFrame();
  overlay.clear();

  for (const d of drones) {
    const pulse = meleeOffsets.get(d.id);
    const x = d.x + (pulse ? pulse[0] : 0);
    const y = d.y + (pulse ? pulse[1] : 0);

    const p = Math.max(0, Math.min(1, d.spawn_progress));
    const spawnScale = 0.5 + 0.5 * p;
    const theme = getPlayerTheme(d.is_mine, d.color_id);
    const themeKey = d.is_mine ? "m" : String(d.color_id);
    const halfSize = d.kind === 2 ? 22 : 16;
    const tex = textures.getOrCreate(`drone:${d.kind}:${themeKey}`, halfSize, (g) => {
      if (d.kind === 0) {
        drawRaider(g, 0, 0, 0, theme, 1, 1);
      } else if (d.kind === 1) {
        drawShooter(g, 0, 0, theme, 1, 1);
      } else {
        drawTitan(g, 0, 0, theme, 1, 1);
      }
    });
    sprites.acquire(tex, x, y, d.kind === 0 ? d.heading : 0, spawnScale, p);

    if (d.overheat > 0) {
      drawOverheat(overlay, x, y, d.kind === 2 ? 22 : 15, d.overheat, animTime);
    }

    if (d.hp_ratio < 0.995) {
      const barW = d.kind === 2 ? 28 : 20;
      const barY = y - (d.kind === 2 ? 22 : 16);
      drawHpBar(overlay, x, barY, barW, 3, d.hp_ratio, d.hp_ratio > 0.4 ? HP_GOOD : HP_LOW, DRONE_STROKE, 0.82);
    }
  }

  sprites.endFrame();
}

function drawRaider(
  g: Graphics,
  x: number,
  y: number,
  heading: number,
  theme: PlayerTheme,
  scale = 1,
  alpha = 1,
): void {
  const cos = Math.cos(heading);
  const sin = Math.sin(heading);
  const px = -sin;
  const py = cos;

  // Истребитель-стрелка с вырезом хвоста (нос вперёд по `heading`).
  const hull = [
    x + cos * 11 * scale,
    y + sin * 11 * scale,
    x + (-cos * 8.5 + px * 7.8) * scale,
    y + (-sin * 8.5 + py * 7.8) * scale,
    x - cos * 4.5 * scale,
    y - sin * 4.5 * scale,
    x + (-cos * 8.5 - px * 7.8) * scale,
    y + (-sin * 8.5 - py * 7.8) * scale,
  ];
  const inner = [
    x + cos * 5.5 * scale,
    y + sin * 5.5 * scale,
    x + (-cos * 3.5 + px * 3) * scale,
    y + (-sin * 3.5 + py * 3) * scale,
    x + (-cos * 3.5 - px * 3) * scale,
    y + (-sin * 3.5 - py * 3) * scale,
  ];
  g.poly(hull)
    .fill({ color: theme.drone, alpha: 0.96 * alpha })
    .stroke({ width: 2.4, color: DRONE_STROKE, alpha })
    .poly(inner)
    .fill({ color: theme.gleam, alpha: 0.9 * alpha });
}

function drawShooter(
  g: Graphics,
  x: number,
  y: number,
  theme: PlayerTheme,
  scale = 1,
  alpha = 1,
): void {
  // Стрелок: ромб в цвете игрока + тёмная оправа и светлый ромб-прицел в центре.
  drawPolygon(g, x, y, 11.5 * scale, 4, 0, theme.drone, 2.4, alpha);
  drawPolygon(g, x, y, 6.4 * scale, 4, 0, theme.dark, 1.1, alpha);
  g.circle(x, y, 2.8 * scale).fill({ color: SHOOTER_SIGHT, alpha: 0.96 * alpha });
}

function drawTitan(
  g: Graphics,
  x: number,
  y: number,
  theme: PlayerTheme,
  scale = 1,
  alpha = 1,
): void {
  // Титан: массивный гекс в цвете игрока + тёмная броня с золотой окантовкой и светлое ядро.
  drawPolygon(g, x, y, 16.5 * scale, 6, 0, theme.drone, 3.2, alpha);
  g.poly(regularPoly(x, y, 10.6 * scale, 6, 0))
    .fill({ color: theme.dark, alpha: 0.95 * alpha })
    .stroke({ width: 1.5, color: TITAN_ARMOR_TRIM, alpha: 0.9 * alpha });
  drawPolygon(g, x, y, 5.4 * scale, 6, 0, theme.gleam, 1.1, alpha);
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
  alpha = 1,
): void {
  g.poly(regularPoly(cx, cy, r, sides, angleOffset)).fill({ color: fill, alpha: 0.96 * alpha });
  if (strokeWidth > 0) {
    g.stroke({ width: strokeWidth, color: DRONE_STROKE, alpha });
  }
}
