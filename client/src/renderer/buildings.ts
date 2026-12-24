/**
 * 3-слойная отрисовка 6 зданий Stratio (Ядро, Генератор, Турель, Казарма, Узел, Движок),
 * уровней Lv2/Lv3, руин с дугой таймера, ремонта, тряски/вспышки и полосок HP в PixiJS v8.
 * Вся анимационная логика (углы стволов, тряска, вспышка, готовность апа Ядра) приходит из Rust.
 */
import type { Graphics } from "pixi.js";
import type { BuildingView } from "../wasm-pkg/stratio_wasm";
import { getPlayerTheme, mixHex, type PlayerTheme } from "./palette";
import { drawHpBar, drawProgressArc, regularPoly, scalePoly } from "./primitives";
import type { SpritePool, TextureCache } from "./sprites";

const BODY_STROKE = 0x0e1013;
const LEVEL_GOLD = 0xe8c584;
const HQ_READY_GOLD = 0xffd166;
const HP_GOOD = 0x81c995;
const HP_LOW = 0xf28b82;
const RUIN_ORANGE = 0xff9f43;
const BODY_SCALE = 0.88;

/** Рисует все видимые здания и руины через `SpritePool` + `TextureCache`, а динамические оверлеи — в `overlay`. */
export function drawBuildings(
  sprites: SpritePool,
  overlay: Graphics,
  textures: TextureCache,
  buildings: ReadonlyArray<BuildingView>,
  unitHex: Float32Array,
  unitRhombuses: ReadonlyArray<Float32Array>,
  hexSize: number,
  animTime: number,
): void {
  sprites.beginFrame();
  overlay.clear();

  const bodyHalfSize = Math.ceil(hexSize + 6);
  let hqReadyPos: [number, number] | null = null;

  for (const b of buildings) {
    const verts = b.rhombus >= 0 ? unitRhombuses[b.rhombus] : unitHex;
    const isRhombus = b.rhombus >= 0;
    const ox = b.center_x + b.shake_x;
    const oy = b.center_y + b.shake_y;

    // Геометрический центр корпуса предвычислен в Rust (`BuildingView.mid_x/mid_y`).
    const midX = b.mid_x + b.shake_x;
    const midY = b.mid_y + b.shake_y;
    const dx = b.center_x - b.mid_x;
    const dy = b.center_y - b.mid_y;

    if (b.is_ruin) {
      const ruinTex = textures.getOrCreate(`ruin:${b.rhombus}`, bodyHalfSize, (g) => {
        drawRuinBody(g, dx, dy, verts, hexSize, isRhombus);
      });
      sprites.acquire(ruinTex, midX, midY);

      // На своих руинах — оранжевая дуга обратного отсчёта блокировки слота (`3.0` с).
      if (b.is_mine && b.ruin_ratio > 0.01) {
        drawProgressArc(overlay, midX, midY, isRhombus ? 12.5 : 21, b.ruin_ratio, 2.4, RUIN_ORANGE, 0.9);
      }
      continue;
    }

    const theme = getPlayerTheme(b.is_mine, b.color_id);
    const themeKey = b.is_mine ? "m" : String(b.color_id);
    const bodyKey = `bld:${b.kind}:${b.level}:${b.rhombus}:${themeKey}:${b.kind === 3 ? b.barracks_drone : 0}`;
    const bodyTex = textures.getOrCreate(bodyKey, bodyHalfSize, (g) => {
      drawStaticBuildingBody(
        g,
        b.kind,
        b.level,
        b.barracks_drone,
        isRhombus,
        dx,
        dy,
        verts,
        unitHex,
        hexSize,
        theme,
      );
    });
    sprites.acquire(bodyTex, midX, midY);

    // Вращающиеся детали поверх корпуса (через спрайты без перерисовки векторной геометрии).
    if (b.kind === 1) {
      const genTex = textures.getOrCreate("gen:diamond", 14, drawGeneratorDiamond);
      sprites.acquire(genTex, midX, midY, animTime * 2.0);
    } else if (b.kind === 2) {
      const barrelTex = textures.getOrCreate(`barrel:${b.turret_mode}:${themeKey}`, 36, (g) => {
        drawTurretBarrel(g, b.turret_mode, theme);
      });
      sprites.acquire(barrelTex, midX, midY, b.turret_angle);
    }

    // Динамические анимированные ядра (Ядро и Движок) — поверх спрайта в `overlay`.
    if (b.kind === 0) {
      const pulse = 0.5 + 0.5 * Math.sin(animTime * 2.8);
      const coreColor = mixHex(theme.hqPulseLow, theme.hqPulseHigh, pulse);
      overlay
        .poly(scalePoly(unitHex, midX, midY, 10))
        .fill({ color: coreColor, alpha: 0.96 })
        .stroke({ width: 1.4, color: BODY_STROKE });
    } else if (b.kind === 5) {
      const coreR = 7.5 + Math.sin(animTime * 4.5) * 1.4;
      overlay.circle(midX, midY, coreR).fill({ color: theme.accent, alpha: 0.95 });
    }

    // Запоминаем позицию готового к апу Ядра, чтобы нарисовать пульсирующий гекс поверх всех зданий.
    if (b.hq_upgrade_ready) {
      hqReadyPos = [ox, oy];
    }

    // Вспышка при попадании (`220` мс).
    if (b.hit_flash > 0.01) {
      const bodyPoly = scalePoly(verts, ox, oy, hexSize, midX, midY, BODY_SCALE);
      overlay.poly(bodyPoly).fill({ color: 0xffffff, alpha: b.hit_flash * 0.45 });
    }

    // Зелёная дуга плавного ремонта.
    if (b.repair_progress >= 0) {
      const arcR = isRhombus ? 11 : 21;
      overlay.circle(midX, midY, arcR).stroke({ width: 3, color: 0x0e1014, alpha: 0.65 });
      drawProgressArc(overlay, midX, midY, arcR, Math.max(0.05, b.repair_progress), 2.6, HP_GOOD, 0.95);
    }

    // Полоска HP (только для повреждённых модулей).
    if (b.hp_ratio < 0.995) {
      const barW = isRhombus ? 22 : 32;
      const barY = midY - (isRhombus ? 13 : hexSize * 0.62);
      drawHpBar(overlay, midX, barY, barW, 4, b.hp_ratio, b.hp_ratio > 0.4 ? HP_GOOD : HP_LOW);
    }
  }

  // Золотой пульсирующий гекс поверх всех зданий при готовности апгрейда Ядра.
  if (hqReadyPos !== null) {
    const pulse = 0.5 + 0.5 * Math.sin(animTime * 4.5);
    const readyPoly = scalePoly(unitHex, hqReadyPos[0], hqReadyPos[1], hexSize + 1.5 + pulse * 2.5);
    overlay.poly(readyPoly).stroke({ width: 2.8, color: HQ_READY_GOLD, alpha: 0.65 + pulse * 0.35 });
  }

  sprites.endFrame();
}

function drawStaticBuildingBody(
  g: Graphics,
  kind: number,
  level: number,
  barracksDrone: number,
  isRhombus: boolean,
  dx: number,
  dy: number,
  verts: Float32Array,
  unitHex: Float32Array,
  hexSize: number,
  theme: PlayerTheme,
): void {
  const fill = theme.bodyColors[kind] ?? theme.bodyColors[0];
  const bodyPoly = scalePoly(verts, dx, dy, hexSize, 0, 0, BODY_SCALE);

  // Слой 1: корпус модуля.
  g.poly(bodyPoly)
    .fill({ color: fill, alpha: 0.96 })
    .stroke({ width: 2, color: BODY_STROKE });

  // Слой 2: вложенные золотые контуры для уровней Lv2 (1) и Lv3 (2).
  for (let lvl = 1; lvl < level; lvl += 1) {
    const innerScale = isRhombus ? BODY_SCALE - 0.16 * lvl : (hexSize * BODY_SCALE - 5 * lvl) / hexSize;
    if (innerScale > 0.2) {
      const innerPoly = scalePoly(verts, dx, dy, hexSize, 0, 0, innerScale);
      g.poly(innerPoly).stroke({ width: 1.3, color: LEVEL_GOLD, alpha: 0.92 });
    }
  }

  // Слой 3: статичные детали модуля вокруг `(0, 0)`.
  if (kind === 2) {
    // Турель: только тёмный круг башни (ствол выводится отдельным вращающимся спрайтом).
    g.circle(0, 0, 15.5)
      .fill({ color: theme.dark, alpha: 0.96 })
      .stroke({ width: 1.5, color: BODY_STROKE });
  } else if (kind === 3) {
    // Казарма: ромб-ангар + утопленный люк-силуэт выбранного дрона.
    g.poly([0, -16, 16, 0, 0, 16, -16, 0])
      .fill({ color: theme.dark, alpha: 0.96 })
      .stroke({ width: 1.4, color: BODY_STROKE });
    drawBarracksHatch(g, 0, 0, barracksDrone, theme);
  } else if (kind === 4) {
    // Узел: внутренний гекс `r = 15` + светлый треугольник `r = 8`.
    g.poly(scalePoly(unitHex, 0, 0, 15))
      .fill({ color: theme.dark, alpha: 0.95 })
      .stroke({ width: 1.4, color: BODY_STROKE });
    g.poly(regularPoly(0, 0, 8, 3, -Math.PI / 2)).fill({ color: theme.accent, alpha: 0.95 });
  } else if (kind === 5) {
    // Движок: внешний тёмный круг (пульсирующее ядро рисуется в `overlay`).
    g.circle(0, 0, Math.min(15, hexSize * 0.44))
      .fill({ color: theme.dark, alpha: 0.96 })
      .stroke({ width: 1.5, color: BODY_STROKE });
  }
}

function drawGeneratorDiamond(g: Graphics): void {
  const r = 8.5;
  const ry = r * 0.78;
  g.poly([r, 0, 0, ry, -r, 0, 0, -ry])
    .fill({ color: LEVEL_GOLD, alpha: 0.95 })
    .stroke({ width: 1.2, color: BODY_STROKE });
}

function drawTurretBarrel(g: Graphics, mode: number, theme: PlayerTheme): void {
  if (mode === 1) {
    // Плазма: широкий ствол `22×14` вдоль `+X` + светящееся ядро.
    drawOrientedRect(g, 0, 0, 1, 0, 0, 22, 7, 0x94a3b8);
    g.circle(10, 0, 4.5).fill({ color: theme.drone });
  } else if (mode === 2) {
    // Осадная: длинный рельс `32×7` + 2 направляющие.
    drawOrientedRect(g, 0, 0, 1, 0, 0, 32, 3.5, 0xcbd5e1);
    drawOrientedRect(g, 0, 5, 1, 0, 2, 26, 1.5, theme.accent);
    drawOrientedRect(g, 0, -5, 1, 0, 2, 26, 1.5, theme.accent);
  } else {
    // Автопушка: сдвоенный тонкий ствол `24×3.4`.
    drawOrientedRect(g, 0, 4, 1, 0, 0, 24, 1.8, 0xc2c7cf);
    drawOrientedRect(g, 0, -4, 1, 0, 0, 24, 1.8, 0xc2c7cf);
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

function drawRuinBody(
  g: Graphics,
  dx: number,
  dy: number,
  verts: Float32Array,
  hexSize: number,
  isRhombus: boolean,
): void {
  const poly = scalePoly(verts, dx, dy, hexSize, 0, 0, BODY_SCALE);
  g.poly(poly)
    .fill({ color: 0x363a44, alpha: 0.92 })
    .stroke({ width: 1.6, color: RUIN_ORANGE, alpha: 0.55 });

  // 5 раскалённых трещин от центра `(0, 0)` + тлеющее ядро.
  const crackLen = isRhombus ? 8 : 15;
  for (let i = 0; i < 5; i += 1) {
    const a = i * 1.256 + 0.3;
    g.moveTo(0, 0).lineTo(Math.cos(a) * crackLen, Math.sin(a) * crackLen);
  }
  g.stroke({ width: 1.2, color: RUIN_ORANGE, alpha: 0.65 })
    .circle(0, 0, isRhombus ? 4.5 : 7)
    .fill({ color: RUIN_ORANGE, alpha: 0.35 })
    .circle(0, 0, isRhombus ? 2.2 : 3.5)
    .fill({ color: 0xfde68a, alpha: 0.7 });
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
