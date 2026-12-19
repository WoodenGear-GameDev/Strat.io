/**
 * Общие графические примитивы PixiJS v8 (`primitives.ts`):
 * пунктирные окружности и отрезки, масштабирование полигонов и правильные многоугольники.
 * Используются в `stage.ts`, `buildings.ts`, `drones.ts` и `fx.ts` без дублирования.
 */
import type { Graphics } from "pixi.js";

/** Рисует пунктирную окружность в `PIXI.Graphics` (кольца арены, `r_eq`, дальность Турели). */
export function drawDashedCircle(
  g: Graphics,
  cx: number,
  cy: number,
  radius: number,
  dashPx: number,
  gapPx: number,
  width: number,
  color: number,
  alpha: number,
): void {
  const step = dashPx + gapPx;
  const count = Math.max(12, Math.round((Math.PI * 2 * radius) / step));
  const arcStep = (Math.PI * 2) / count;
  const dashArc = arcStep * (dashPx / step);

  for (let i = 0; i < count; i += 1) {
    const a0 = i * arcStep;
    g.moveTo(cx + Math.cos(a0) * radius, cy + Math.sin(a0) * radius).arc(
      cx,
      cy,
      radius,
      a0,
      a0 + dashArc,
    );
  }
  g.stroke({ width, color, alpha });
}

/** Рисует пунктирный отрезок от `(x0, y0)` до `(x1, y1)`. */
export function drawDashedSegment(
  g: Graphics,
  x0: number,
  y0: number,
  x1: number,
  y1: number,
  dashPx: number,
  gapPx: number,
  width: number,
  color: number,
  alpha: number,
): void {
  const dx = x1 - x0;
  const dy = y1 - y0;
  const len = Math.hypot(dx, dy);
  if (len < 1) {
    return;
  }
  const ux = dx / len;
  const uy = dy / len;
  const step = dashPx + gapPx;
  for (let d = 0; d < len; d += step) {
    const d1 = Math.min(d + dashPx, len);
    g.moveTo(x0 + ux * d, y0 + uy * d).lineTo(x0 + ux * d1, y0 + uy * d1);
  }
  g.stroke({ width, color, alpha });
}

/** Масштабирует единичный полигон `verts` вокруг `(ox, oy)` на радиус `radius` и вокруг `pivot` на `scale`. */
export function scalePoly(
  verts: Float32Array,
  ox: number,
  oy: number,
  radius: number,
  pivotX = ox,
  pivotY = oy,
  scale = 1,
): number[] {
  const out: number[] = [];
  for (let i = 0; i < verts.length; i += 2) {
    out.push(
      pivotX + (ox + verts[i] * radius - pivotX) * scale,
      pivotY + (oy + verts[i + 1] * radius - pivotY) * scale,
    );
  }
  return out;
}

/** Строит вершины правильного `sides`-угольника радиуса `r` с начальным углом `offset`. */
export function regularPoly(cx: number, cy: number, r: number, sides: number, offset: number): number[] {
  const out: number[] = [];
  for (let i = 0; i < sides; i += 1) {
    const a = offset + (i * Math.PI * 2) / sides;
    out.push(cx + Math.cos(a) * r, cy + Math.sin(a) * r);
  }
  return out;
}

/** Рисует прогресс-дугу от вершины (`-π/2`) по часовой стрелке на долю `ratio` (`0..1`). */
export function drawProgressArc(
  g: Graphics,
  cx: number,
  cy: number,
  radius: number,
  ratio: number,
  width: number,
  color: number,
  alpha: number,
): void {
  const start = -Math.PI / 2;
  g.moveTo(cx, cy - radius)
    .arc(cx, cy, radius, start, start + Math.PI * 2 * ratio)
    .stroke({ width, color, alpha });
}

/** Рисует полоску HP по центру `(cx, y)` с фоновой подложкой и заливкой `ratio`. */
export function drawHpBar(
  g: Graphics,
  cx: number,
  y: number,
  width: number,
  height: number,
  ratio: number,
  fillColor: number,
  bgColor = 0x0e1013,
  bgAlpha = 0.85,
): void {
  const x = cx - width * 0.5;
  g.rect(x, y, width, height)
    .fill({ color: bgColor, alpha: bgAlpha })
    .rect(x, y, width * Math.max(0, ratio), height)
    .fill({ color: fillColor, alpha: 0.95 });
}
