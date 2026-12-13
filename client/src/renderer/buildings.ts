/**
 * 3-слойная отрисовка 6 зданий Stratio (Ядро, Генератор, Турель, Казарма, Узел, Движок),
 * уровней Lv2/Lv3, руин с дугой таймера, ремонта, тряски/вспышки и полосок HP в PixiJS v8.
 * Вся анимационная логика (углы стволов, тряска, вспышка, готовность апа Ядра) приходит из Rust.
 */
import type { Graphics } from "pixi.js";
import type { BuildingView } from "./types";

const BODY_STROKE = 0x0e1013;
const LEVEL_GOLD = 0xe8c584;
const HQ_READY_GOLD = 0xffd166;
const HP_GOOD = 0x81c995;
const HP_LOW = 0xf28b82;
const RUIN_ORANGE = 0xff9f43;
const BODY_SCALE = 0.88;

const MY_BODY_COLORS = [0x2fa39a, 0x4a78c2, 0x4a78c2, 0x4a78c2, 0x3f8ca8, 0x4f6d9a];
const ENEMY_BODY_COLORS = [0xdf4d6a, 0xc95b62, 0xc95b62, 0xc95b62, 0xd4556b, 0xa65545];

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

  for (const b of buildings) {
    const verts = b.rhombus >= 0 ? unitRhombuses[b.rhombus] : unitHex;
    const ox = b.center_x + b.shake_x;
    const oy = b.center_y + b.shake_y;
    const isRhombus = b.rhombus >= 0;

    // Геометрический центр корпуса (для ромба — середина главной диагонали, для гекса — `(ox, oy)`).
    const midX = isRhombus ? ox + verts[4] * hexSize * 0.5 : ox;
    const midY = isRhombus ? oy + verts[5] * hexSize * 0.5 : oy;

    if (b.is_ruin) {
      drawRuin(g, ox, oy, midX, midY, verts, hexSize, isRhombus, b.is_mine, b.ruin_ratio);
      continue;
    }

    const bodyScale = BODY_SCALE;
    const bodyPoly = scalePoly(verts, ox, oy, hexSize, midX, midY, bodyScale);
    const fill = (b.is_mine ? MY_BODY_COLORS : ENEMY_BODY_COLORS)[b.kind] ?? MY_BODY_COLORS[0];

    // Слой 1: корпус модуля.
    g.poly(bodyPoly)
      .fill({ color: fill, alpha: 0.96 })
      .stroke({ width: 2, color: BODY_STROKE });

    // Слой 2: вложенные золотые контуры для уровней Lv2 (1) и Lv3 (2).
    for (let lvl = 1; lvl < b.level; lvl += 1) {
      const innerScale = isRhombus ? bodyScale - 0.16 * lvl : (hexSize * bodyScale - 5 * lvl) / hexSize;
      if (innerScale > 0.2) {
        const innerPoly = scalePoly(verts, ox, oy, hexSize, midX, midY, innerScale);
        g.poly(innerPoly).stroke({ width: 1.3, color: LEVEL_GOLD, alpha: 0.92 });
      }
    }

    // Слой 3: функциональные детали по виду здания.
    drawBuildingDetails(g, b, midX, midY, unitHex, hexSize, animTime);

    // Золотой пульсирующий гекс поверх Ядра при готовности апа.
    if (b.hq_upgrade_ready) {
      const pulse = 0.5 + 0.5 * Math.sin(animTime * 4.5);
      const readyPoly = scalePoly(unitHex, ox, oy, hexSize + 1.5 + pulse * 2.5);
      g.poly(readyPoly).stroke({ width: 2.8, color: HQ_READY_GOLD, alpha: 0.65 + pulse * 0.35 });
    }

    // Белый контур выделенного модуля.
    if (b.is_selected) {
      g.poly(bodyPoly).stroke({ width: 3, color: 0xffffff, alpha: 0.95 });
    }

    // Вспышка при попадании (`220` мс).
    if (b.hit_flash > 0.01) {
      g.poly(bodyPoly).fill({ color: 0xffffff, alpha: b.hit_flash * 0.45 });
    }

    // Зелёная дуга плавного ремонта.
    if (b.repair_progress >= 0) {
      const arcR = isRhombus ? 11 : 21;
      g.circle(midX, midY, arcR).stroke({ width: 3, color: 0x0e1014, alpha: 0.65 });
      const start = -Math.PI / 2;
      const end = start + Math.PI * 2 * Math.max(0.05, b.repair_progress);
      g.moveTo(midX, midY - arcR)
        .arc(midX, midY, arcR, start, end)
        .stroke({ width: 2.6, color: HP_GOOD, alpha: 0.95 });
    }

    // Полоска HP (только для повреждённых модулей).
    if (b.hp_ratio < 0.995) {
      const barW = isRhombus ? 22 : 32;
      const barY = midY - (isRhombus ? 13 : hexSize * 0.62);
      g.rect(midX - barW * 0.5, barY, barW, 4)
        .fill({ color: 0x0e1013, alpha: 0.85 })
        .rect(midX - barW * 0.5, barY, barW * Math.max(0, b.hp_ratio), 4)
        .fill({ color: b.hp_ratio > 0.4 ? HP_GOOD : HP_LOW, alpha: 0.95 });
    }
  }
}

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
    g.moveTo(cx + Math.cos(a0) * radius, cy + Math.sin(a0) * radius)
      .arc(cx, cy, radius, a0, a0 + dashArc);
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

function drawBuildingDetails(
  g: Graphics,
  b: BuildingView,
  cx: number,
  cy: number,
  unitHex: Float32Array,
  hexSize: number,
  animTime: number,
): void {
  const mine = b.is_mine;
  if (b.kind === 0) {
    // Ядро: центральный пульсирующий гекс `r = 10`.
    const pulse = 0.5 + 0.5 * Math.sin(animTime * 2.8);
    const coreColor = mine
      ? rgbHex(62 + pulse * 92, 158 + pulse * 68, 212 + pulse * 43)
      : rgbHex(210 + pulse * 45, 76 + pulse * 44, 102 + pulse * 36);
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
      .fill({ color: mine ? 0x385b96 : 0x9c3c4c, alpha: 0.96 })
      .stroke({ width: 1.5, color: BODY_STROKE });
    drawTurretBarrel(g, cx, cy, b.turret_angle, b.turret_mode, mine);
    return;
  }

  if (b.kind === 3) {
    // Казарма: ромб-ангар + утопленный люк-силуэт выбранного дрона + `||` паузы.
    const hanger = [cx, cy - 16, cx + 16, cy, cx, cy + 16, cx - 16, cy];
    g.poly(hanger)
      .fill({ color: mine ? 0x284777 : 0x8f3644, alpha: 0.96 })
      .stroke({ width: 1.4, color: BODY_STROKE });
    drawBarracksHatch(g, cx, cy, b.barracks_drone, mine);
    if (b.barracks_paused) {
      g.circle(cx, cy, 11)
        .fill({ color: 0x0e1013, alpha: 0.8 })
        .rect(cx - 4.5, cy - 5, 3, 10)
        .fill({ color: LEVEL_GOLD })
        .rect(cx + 1.5, cy - 5, 3, 10)
        .fill({ color: LEVEL_GOLD });
    }
    return;
  }

  if (b.kind === 4) {
    // Узел: внутренний гекс `r = 15` + светлый треугольник `r = 8`.
    g.poly(scalePoly(unitHex, cx, cy, 15))
      .fill({ color: mine ? 0x255b70 : 0x9c4352, alpha: 0.95 })
      .stroke({ width: 1.4, color: BODY_STROKE });
    const tri = regularPoly(cx, cy, 8, 3, -Math.PI / 2);
    g.poly(tri).fill({ color: mine ? 0xa8c7fa : 0xfca5a5, alpha: 0.95 });
    return;
  }

  // Движок (5): тёмный круг `r = 15` + пульсирующее ядро.
  const coreR = 7.5 + Math.sin(animTime * 4.5) * 1.4;
  g.circle(cx, cy, Math.min(15, hexSize * 0.44))
    .fill({ color: mine ? 0x263b5c : 0x7f3c31, alpha: 0.96 })
    .stroke({ width: 1.5, color: BODY_STROKE })
    .circle(cx, cy, coreR)
    .fill({ color: mine ? 0x7dd3fc : 0xfdba74, alpha: 0.95 });
}

function drawTurretBarrel(
  g: Graphics,
  cx: number,
  cy: number,
  angle: number,
  mode: number,
  mine: boolean,
): void {
  const cos = Math.cos(angle);
  const sin = Math.sin(angle);
  const px = -sin;
  const py = cos;

  if (mode === 1) {
    // Плазма: широкий ствол `22×14` + светящееся ядро.
    drawOrientedRect(g, cx, cy, cos, sin, 0, 22, 7, 0x94a3b8);
    g.circle(cx + cos * 10, cy + sin * 10, 4.5).fill({ color: mine ? 0x38bdf8 : 0xfb7185 });
  } else if (mode === 2) {
    // Осадная: длинный рельс `32×7` + 2 направляющие.
    drawOrientedRect(g, cx, cy, cos, sin, 0, 32, 3.5, 0xcbd5e1);
    drawOrientedRect(g, cx + px * 5, cy + py * 5, cos, sin, 2, 26, 1.5, mine ? 0x60a5fa : 0xfda4af);
    drawOrientedRect(g, cx - px * 5, cy - py * 5, cos, sin, 2, 26, 1.5, mine ? 0x60a5fa : 0xfda4af);
  } else {
    // Автопушка: сдвоенный тонкий ствол `24×3.4`.
    drawOrientedRect(g, cx + px * 4, cy + py * 4, cos, sin, 0, 24, 1.8, 0xc2c7cf);
    drawOrientedRect(g, cx - px * 4, cy - py * 4, cos, sin, 0, 24, 1.8, 0xc2c7cf);
  }
}

function drawBarracksHatch(g: Graphics, cx: number, cy: number, droneKind: number, mine: boolean): void {
  const hatchColor = 0x101826;
  const accent = mine ? 0x93c5fd : 0xfca5a5;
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
    const arcR = isRhombus ? 12.5 : 21;
    const start = -Math.PI / 2;
    g.moveTo(midX, midY - arcR)
      .arc(midX, midY, arcR, start, start + Math.PI * 2 * ruinRatio)
      .stroke({ width: 2.4, color: RUIN_ORANGE, alpha: 0.9 });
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

function scalePoly(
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

function regularPoly(cx: number, cy: number, r: number, sides: number, offset: number): number[] {
  const out: number[] = [];
  for (let i = 0; i < sides; i += 1) {
    const a = offset + (i * Math.PI * 2) / sides;
    out.push(cx + Math.cos(a) * r, cy + Math.sin(a) * r);
  }
  return out;
}

function rgbHex(r: number, g: number, b: number): number {
  return ((Math.round(r) & 0xff) << 16) | ((Math.round(g) & 0xff) << 8) | (Math.round(b) & 0xff);
}
