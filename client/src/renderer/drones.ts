/**
 * Отрисовка дронов 3 типов (Рейдер, Стрелок, Титан), полосок HP, полярной дуги маршрута
 * и ретикла `SquadTarget` в PixiJS v8.
 * Опирается на docs/roadmap.md (Этап A.5) и docs/client_and_controls.md §1, §4.
 */
import type { Graphics } from "pixi.js";

/** Палитра 8 цветов игроков (индекс совпадает с `color_id` на сервере). */
const PLAYER_COLORS: ReadonlyArray<number> = [
  0x38bdf8, // 0: голубой
  0xf87171, // 1: красный
  0x4ade80, // 2: зелёный
  0xfbbf24, // 3: жёлтый
  0xc084fc, // 4: фиолетовый
  0xfb923c, // 5: оранжевый
  0x2dd4bf, // 6: бирюзовый
  0xf472b6, // 7: розовый
];

const RAIDER_RADIUS = 8.5;
const SHOOTER_RADIUS = 9.5;
const TITAN_RADIUS = 14.0;

/**
 * Рисует полярную дугу маршрута от базы к `SquadTarget` и ретикл в конечной точке.
 * `arcPoints` приходит из Rust плоским массивом `[x0, y0, x1, y1, ...]`.
 */
export function drawSquadArcAndReticle(graphics: Graphics, arcPoints: Float32Array): void {
  graphics.clear();
  if (arcPoints.length < 4) {
    return;
  }

  // Рисуем полярную дугу пунктирными сегментами (через один отрезок).
  for (let i = 0; i + 3 < arcPoints.length; i += 4) {
    graphics
      .moveTo(arcPoints[i], arcPoints[i + 1])
      .lineTo(arcPoints[i + 2], arcPoints[i + 3])
      .stroke({ width: 2, color: 0x38bdf8, alpha: 0.55 });
  }

  // Ретикл в конечной точке `SquadTarget`.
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

/**
 * Рисует всех живых дронов на арене из плоского массива `engine.drones()`.
 * На каждого дрона ровно 7 чисел: `[x, y, kind (0..2), color_id, hp_ratio, is_mine, drone_id]`.
 */
export function drawDrones(
  graphics: Graphics,
  drones: Float32Array,
  meleeOffsets: Map<number, [number, number]>,
): void {
  graphics.clear();

  for (let i = 0; i + 6 < drones.length; i += 7) {
    const droneId = Math.round(drones[i + 6]);
    const pulse = meleeOffsets.get(droneId);
    const x = drones[i] + (pulse ? pulse[0] : 0);
    const y = drones[i + 1] + (pulse ? pulse[1] : 0);
    const kind = Math.round(drones[i + 2]);
    const colorId = Math.round(drones[i + 3]);
    const hpRatio = drones[i + 4];
    const isMine = drones[i + 5] > 0.5;

    const fill = PLAYER_COLORS[colorId % PLAYER_COLORS.length] ?? PLAYER_COLORS[0];
    const stroke = isMine ? 0xffffff : 0x0f172a;

    if (kind === 0) {
      // Рейдер — треугольник.
      drawPolygon(graphics, x, y, RAIDER_RADIUS, 3, -Math.PI / 2, fill, stroke);
    } else if (kind === 1) {
      // Стрелок — ромб (4 вершины).
      drawPolygon(graphics, x, y, SHOOTER_RADIUS, 4, 0, fill, stroke);
    } else {
      // Титан — крупный шестиугольник.
      drawPolygon(graphics, x, y, TITAN_RADIUS, 6, 0, fill, stroke);
    }

    // Показываем мини-полоску HP, если дрон получил урон (например, во внутреннем кольце).
    if (hpRatio < 0.995) {
      const barW = kind === 2 ? 26 : 18;
      const barY = y - (kind === 2 ? TITAN_RADIUS : SHOOTER_RADIUS) - 7;
      graphics
        .rect(x - barW * 0.5, barY, barW, 3)
        .fill({ color: 0x0f172a, alpha: 0.8 })
        .rect(x - barW * 0.5, barY, barW * Math.max(0, hpRatio), 3)
        .fill({ color: hpRatio > 0.4 ? 0x22c55e : 0xef4444, alpha: 0.95 });
    }
  }
}

/** Рисует правильный `sides`-угольник радиуса `r` с центром `(cx, cy)`. */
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
