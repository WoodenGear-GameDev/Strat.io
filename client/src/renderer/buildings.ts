/**
 * 3-слойная отрисовка 6 зданий Stratio (Ядро, Генератор, Турель, Казарма, Узел, Движок),
 * уровней Lv2/Lv3, руин с дугой таймера, ремонта, тряски/вспышки и полосок HP в PixiJS v8.
 * Вся анимационная логика (углы стволов, тряска, вспышка, готовность апа Ядра) приходит из Rust.
 */
import type { Graphics } from "pixi.js";
import type { BuildingView } from "../wasm-pkg/stratio_wasm";
import { getPlayerTheme, mixHex, type PlayerTheme } from "./palette";
import { drawHpBar, drawProgressArc, regularPoly, scalePoly } from "./primitives";

const BODY_STROKE = 0x0e1013;
const LEVEL_GOLD = 0xe8c584;
const HQ_READY_GOLD = 0xffd166;
const HP_GOOD = 0x81c995;
const HP_LOW = 0xf28b82;
const RUIN_ORANGE = 0xff9f43;
const BODY_SCALE = 0.88;

/** Рисует все видимые здания и руины в один `PIXI.Graphics` по 3-слойной схеме прототипа. */
export function drawBuildings(
  g: Graphics,
  buildings: ReadonlyArray<BuildingView>,
  unitHex: Float32Array,
  unitRhombuses: ReadonlyArray<Float32Array>,
  hexSize: number,
  animTime: number,
): void {
  g.clear();

  let hqReadyPos: [number, number] | null = null;
  for (const b of buildings) {
    const verts = b.rhombus >= 0 ? unitRhombuses[b.rhombus] : unitHex;
    const ox = b.center_x + b.shake_x;
    const oy = b.center_y + b.shake_y;
    const isRhombus = b.rhombus >= 0;

    // Геометрический центр корпуса предвычислен в Rust (`BuildingView.mid_x/mid_y`).
    const midX = b.mid_x + b.shake_x;
    const midY = b.mid_y + b.shake_y;

    if (b.is_ruin) {
      drawRuin(g, ox, oy, midX, midY, verts, hexSize, isRhombus, b.is_mine, b.ruin_ratio);
      continue;
    }

    const bodyPoly = scalePoly(verts, ox, oy, hexSize, midX, midY, BODY_SCALE);
    const theme = getPlayerTheme(b.is_mine, b.color_id);
    const fill = theme.bodyColors[b.kind] ?? theme.bodyColors[0];

    // Слой 1: корпус модуля.
    g.poly(bodyPoly)
      .fill({ color: fill, alpha: 0.96 })
      .stroke({ width: 2, color: BODY_STROKE });

    // Слой 2: вложенные золотые контуры для уровней Lv2 (1) и Lv3 (2).
    for (let lvl = 1; lvl < b.level; lvl += 1) {
      const innerScale = isRhombus ? BODY_SCALE - 0.16 * lvl : (hexSize * BODY_SCALE - 5 * lvl) / hexSize;
      if (innerScale > 0.2) {
        const innerPoly = scalePoly(verts, ox, oy, hexSize, midX, midY, innerScale);
        g.poly(innerPoly).stroke({ width: 1.3, color: LEVEL_GOLD, alpha: 0.92 });
      }
    }

    // Слой 3: функциональные детали по виду здания.
    drawBuildingDetails(g, b, theme, midX, midY, unitHex, hexSize, animTime);

    // Запоминаем позицию готового к апу Ядра, чтобы нарисовать пульсирующий гекс поверх всех зданий.
    if (b.hq_upgrade_ready) {
      hqReadyPos = [ox, oy];
    }

    // Вспышка при попадании (`220` мс).
    if (b.hit_flash > 0.01) {
      g.poly(bodyPoly).fill({ color: 0xffffff, alpha: b.hit_flash * 0.45 });
    }

    // Зелёная дуга плавного ремонта.
    if (b.repair_progress >= 0) {
      const arcR = isRhombus ? 11 : 21;
      g.circle(midX, midY, arcR).stroke({ width: 3, color: 0x0e1014, alpha: 0.65 });
      drawProgressArc(g, midX, midY, arcR, Math.max(0.05, b.repair_progress), 2.6, HP_GOOD, 0.95);
    }

    // Полоска HP (только для повреждённых модулей).
    if (b.hp_ratio < 0.995) {
      const barW = isRhombus ? 22 : 32;
      const barY = midY - (isRhombus ? 13 : hexSize * 0.62);
      drawHpBar(g, midX, barY, barW, 4, b.hp_ratio, b.hp_ratio > 0.4 ? HP_GOOD : HP_LOW);
    }
  }

  // Золотой пульсирующий гекс поверх всех зданий при готовности апгрейда Ядра.
  if (hqReadyPos !== null) {
    const pulse = 0.5 + 0.5 * Math.sin(animTime * 4.5);
    const readyPoly = scalePoly(unitHex, hqReadyPos[0], hqReadyPos[1], hexSize + 1.5 + pulse * 2.5);
    g.poly(readyPoly).stroke({ width: 2.8, color: HQ_READY_GOLD, alpha: 0.65 + pulse * 0.35 });
  }
}

function drawBuildingDetails(
  g: Graphics,
  b: BuildingView,
  theme: PlayerTheme,
  cx: number,
  cy: number,
  unitHex: Float32Array,
  hexSize: number,
  animTime: number,
): void {
  if (b.kind === 0) {
    // Ядро: центральный пульсирующий гекс `r = 10`.
    const pulse = 0.5 + 0.5 * Math.sin(animTime * 2.8);
    const coreColor = mixHex(theme.hqPulseLow, theme.hqPulseHigh, pulse);
    g.poly(scalePoly(unitHex, cx, cy, 10))
      .fill({ color: coreColor, alpha: 0.96 })
      .stroke({ width: 1.4, color: BODY_STROKE });
    return;
  }

  if (b.kind === 1) {
    // Генератор: вращающийся золотой ромб `r = 8.5` строго в центре сектора.
    const angle = animTime * 2.0;
    const r = 8.5;
    const cos = Math.cos(angle);
    const sin = Math.sin(angle);
    const poly = [
      cx + cos * r,
      cy + sin * r,
      cx - sin * (r * 0.78),
      cy + cos * (r * 0.78),
      cx - cos * r,
      cy - sin * r,
      cx + sin * (r * 0.78),
      cy - cos * (r * 0.78),
    ];
    g.poly(poly)
      .fill({ color: LEVEL_GOLD, alpha: 0.95 })
      .stroke({ width: 1.2, color: BODY_STROKE });
    return;
  }

  if (b.kind === 2) {
    // Турель: башня + 3 разных ствола по `turret_mode` с поворотом на `turret_angle`.
    g.circle(cx, cy, 15.5)
      .fill({ color: theme.dark, alpha: 0.96 })
      .stroke({ width: 1.5, color: BODY_STROKE });
    drawTurretBarrel(g, cx, cy, b.turret_angle, b.turret_mode, theme);
    return;
  }

  if (b.kind === 3) {
    // Казарма: ромб-ангар + утопленный люк-силуэт выбранного дрона.
    const hanger = [cx, cy - 16, cx + 16, cy, cx, cy + 16, cx - 16, cy];
    g.poly(hanger)
      .fill({ color: theme.dark, alpha: 0.96 })
      .stroke({ width: 1.4, color: BODY_STROKE });
    drawBarracksHatch(g, cx, cy, b.barracks_drone, theme);
    return;
  }

  if (b.kind === 4) {
    // Узел: внутренний гекс `r = 15` + светлый треугольник `r = 8`.
    g.poly(scalePoly(unitHex, cx, cy, 15))
      .fill({ color: theme.dark, alpha: 0.95 })
      .stroke({ width: 1.4, color: BODY_STROKE });
    const tri = regularPoly(cx, cy, 8, 3, -Math.PI / 2);
    g.poly(tri).fill({ color: theme.accent, alpha: 0.95 });
    return;
  }

  // Движок (5): тёмный круг `r = 15` + пульсирующее ядро.
  const coreR = 7.5 + Math.sin(animTime * 4.5) * 1.4;
  g.circle(cx, cy, Math.min(15, hexSize * 0.44))
    .fill({ color: theme.dark, alpha: 0.96 })
    .stroke({ width: 1.5, color: BODY_STROKE })
    .circle(cx, cy, coreR)
    .fill({ color: theme.accent, alpha: 0.95 });
}

function drawTurretBarrel(
  g: Graphics,
  cx: number,
  cy: number,
  angle: number,
  mode: number,
  theme: PlayerTheme,
): void {
  const cos = Math.cos(angle);
  const sin = Math.sin(angle);
  const px = -sin;
  const py = cos;

  if (mode === 1) {
    // Плазма: широкий ствол `22×14` + светящееся ядро.
    drawOrientedRect(g, cx, cy, cos, sin, 0, 22, 7, 0x94a3b8);
    g.circle(cx + cos * 10, cy + sin * 10, 4.5).fill({ color: theme.drone });
  } else if (mode === 2) {
    // Осадная: длинный рельс `32×7` + 2 направляющие.
    drawOrientedRect(g, cx, cy, cos, sin, 0, 32, 3.5, 0xcbd5e1);
    drawOrientedRect(g, cx + px * 5, cy + py * 5, cos, sin, 2, 26, 1.5, theme.accent);
    drawOrientedRect(g, cx - px * 5, cy - py * 5, cos, sin, 2, 26, 1.5, theme.accent);
  } else {
    // Автопушка: сдвоенный тонкий ствол `24×3.4`.
    drawOrientedRect(g, cx + px * 4, cy + py * 4, cos, sin, 0, 24, 1.8, 0xc2c7cf);
    drawOrientedRect(g, cx - px * 4, cy - py * 4, cos, sin, 0, 24, 1.8, 0xc2c7cf);
  }
}

function drawBarracksHatch(
  g: Graphics,
  cx: number,
  cy: number,
  droneKind: number,
  theme: PlayerTheme,
): void {
  const hatchColor = 0x101826;
  const accent = theme.accent;
  if (droneKind === 1) {
    g.poly(regularPoly(cx, cy, 8, 4, 0))
      .fill({ color: hatchColor })
      .stroke({ width: 1.2, color: accent })
      .circle(cx, cy, 3)
      .fill({ color: accent });
  } else if (droneKind === 2) {
    g.poly(regularPoly(cx, cy, 9.5, 6, 0))
      .fill({ color: hatchColor })
      .stroke({ width: 1.3, color: accent })
      .poly(regularPoly(cx, cy, 4.8, 6, 0))
      .fill({ color: accent, alpha: 0.75 });
  } else {
    g.poly([cx, cy - 8.5, cx + 6.5, cy + 7, cx, cy + 3.5, cx - 6.5, cy + 7])
      .fill({ color: hatchColor })
      .stroke({ width: 1.2, color: accent });
  }
}

function drawRuin(
  g: Graphics,
  ox: number,
  oy: number,
  midX: number,
  midY: number,
  verts: Float32Array,
  hexSize: number,
  isRhombus: boolean,
  isMine: boolean,
  ruinRatio: number,
): void {
  const poly = scalePoly(verts, ox, oy, hexSize, midX, midY, BODY_SCALE);
  g.poly(poly)
    .fill({ color: 0x363a44, alpha: 0.92 })
    .stroke({ width: 1.6, color: RUIN_ORANGE, alpha: 0.55 });

  // 5 раскалённых трещин от центра + тлеющее ядро.
  const crackLen = isRhombus ? 8 : 15;
  for (let i = 0; i < 5; i += 1) {
    const a = i * 1.256 + 0.3;
    g.moveTo(midX, midY).lineTo(midX + Math.cos(a) * crackLen, midY + Math.sin(a) * crackLen);
  }
  g.stroke({ width: 1.2, color: RUIN_ORANGE, alpha: 0.65 })
    .circle(midX, midY, isRhombus ? 4.5 : 7)
    .fill({ color: RUIN_ORANGE, alpha: 0.35 })
    .circle(midX, midY, isRhombus ? 2.2 : 3.5)
    .fill({ color: 0xfde68a, alpha: 0.7 });

  // На своих руинах — оранжевая дуга обратного отсчёта блокировки слота (`3.0` с).
  if (isMine && ruinRatio > 0.01) {
    drawProgressArc(g, midX, midY, isRhombus ? 12.5 : 21, ruinRatio, 2.4, RUIN_ORANGE, 0.9);
  }
}

function drawOrientedRect(
  g: Graphics,
  cx: number,
  cy: number,
  cos: number,
  sin: number,
  startDist: number,
  endDist: number,
  halfW: number,
  color: number,
): void {
  const px = -sin * halfW;
  const py = cos * halfW;
  const x0 = cx + cos * startDist;
  const y0 = cy + sin * startDist;
  const x1 = cx + cos * endDist;
  const y1 = cy + sin * endDist;
  g.poly([x0 + px, y0 + py, x1 + px, y1 + py, x1 - px, y1 - py, x0 - px, y0 - py])
    .fill({ color })
    .stroke({ width: 1.1, color: BODY_STROKE });
}
