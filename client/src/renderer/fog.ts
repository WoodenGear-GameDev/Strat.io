/**
 * Визуальный слой тумана войны в PixiJS v8 (`fog.ts`).
 * Затемняет арену за пределами кругов обзора игрока через родной метод `Graphics.cut()`.
 */
import type { Graphics } from "pixi.js";

/**
 * Перерисовывает маску тумана войны по плоскому массиву кругов обзора `[x, y, r, ...]`.
 * Всё внутри кругов обзора остаётся полностью прозрачным, остальная арена затемнена.
 */
export function drawFogOfWar(
  graphics: Graphics,
  mapRadius: number,
  visionCircles: Float32Array,
): void {
  graphics.clear();

  // Накрываем всю арену с небольшим запасом тёмным полупрозрачным кругом.
  graphics
    .circle(0, 0, mapRadius + 300)
    .fill({ color: 0x050810, alpha: 0.58 });

  // Вырезаем («прожигаем») все раскрытые круги обзора игрока (база, Узлы, живые дроны).
  for (let i = 0; i + 2 < visionCircles.length; i += 3) {
    graphics.circle(visionCircles[i], visionCircles[i + 1], visionCircles[i + 2]).cut();
  }
}
