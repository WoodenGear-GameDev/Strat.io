// Процедурный атлас текстур для PixiJS v8 (`client/src/render/atlas.ts`).
// Геометрия гекса и 3 ромбов запекается в `Texture` один раз при старте
// строго по формулам flat-top из `crates/stratio-protocol/src/hex.rs`
// (вершины V0..V5 на углах 0°, 60°, 120°, 180°, 240°, 300°).

import { Application, Graphics, Rectangle, Texture } from "pixi.js";

const SQRT_3 = 1.7320508;

export interface GameAtlas {
  /** Текстура полного гекса (Ядро). */
  core: Texture;
  /** Текстуры 3 ромбов Генератора Ур. 1 (индексы 0, 1, 2 вокруг центра гекса). */
  rhombusLv1: readonly [Texture, Texture, Texture];
  /** Текстуры 3 ромбов Генератора Ур. 2 (с яркой внутренней рамкой). */
  rhombusLv2: readonly [Texture, Texture, Texture];
  /** Текстура Турели (Автопушка Ур. 1) — полный гекс с башней и стволом. */
  turretLv1: Texture;
  /** Текстура Турели (Автопушка Ур. 2) — усиленная платформа с двойным стволом. */
  turretLv2: Texture;
  /** Трассер летящего снаряда Автопушки. */
  projectile: Texture;
  /** Прицельное кольцо активного ручного фокуса базы. */
  focusRing: Texture;
  /** Белый квадрат 4×4 для пула полосок HP (масштабируется и красится через `tint`). */
  hpPixel: Texture;
  /** Тонкое кольцо зоны застройки вокруг Ядра (`zoneRadius`). */
  zoneRing: Texture;
  /** Полупрозрачная аура стартового щита неуязвимости Ядра. */
  shield: Texture;
}

/** Возвращает 6 вершин flat-top гекса `V0..V5` со стороной `r` вокруг `(0, 0)`. */
function flatTopHexVertices(r: number): readonly [number, number][] {
  const half = r * 0.5;
  const h = r * (SQRT_3 * 0.5);
  return [
    [r, 0], // V0 (0°)
    [half, h], // V1 (60°)
    [-half, h], // V2 (120°)
    [-r, 0], // V3 (180°)
    [-half, -h], // V4 (240°)
    [half, -h], // V5 (300°)
  ];
}

/** Запекает `Graphics` в текстуру с симметричным кадром вокруг `(0, 0)` (PixiJS v8 `Rectangle`). */
function bakeCentered(app: Application, graphics: Graphics, halfSize: number): Texture {
  const size = Math.ceil(halfSize * 2);
  const frame = new Rectangle(-halfSize, -halfSize, size, size);
  const texture = app.renderer.generateTexture({
    target: graphics,
    frame,
    resolution: 2,
  });
  graphics.destroy();
  return texture;
}

/** Создаёт текстуру одного из 3 ромбов (`0`, `1`, `2`) в системе координат центра гекса `(0, 0)`. */
function bakeRhombus(
  app: Application,
  hexSize: number,
  rhombusIdx: 0 | 1 | 2,
  isLv2: boolean,
): Texture {
  const pad = Math.ceil(hexSize + 4);
  const verts = flatTopHexVertices(hexSize - 1.2);
  const i0 = rhombusIdx * 2;
  const i1 = (i0 + 1) % 6;
  const i2 = (i0 + 2) % 6;

  const vA = verts[i0];
  const vB = verts[i1];
  const vC = verts[i2];
  if (!vA || !vB || !vC) {
    throw new Error("Invalid flat-top hex vertex index");
  }

  const g = new Graphics()
    .poly([0, 0, vA[0], vA[1], vB[0], vB[1], vC[0], vC[1]], true)
    .fill({ color: 0xffffff, alpha: isLv2 ? 0.96 : 0.78 })
    .stroke({ width: isLv2 ? 2.4 : 1.6, color: 0x0b0f17, alignment: 1 });

  if (isLv2) {
    // Внутренний светлый маркер отличает Генератор Ур. 2 от Ур. 1 на любом зуме.
    const cx = vB[0] * 0.5;
    const cy = vB[1] * 0.5;
    g.circle(cx, cy, hexSize * 0.16).fill({ color: 0xffffff, alpha: 1.0 });
    g.circle(cx, cy, hexSize * 0.16).stroke({ width: 1.4, color: 0x0b0f17 });
  }

  return bakeCentered(app, g, pad);
}

/** Строит все процедурные текстуры Шага 1.2 один раз при инициализации приложения. */
export function createGameAtlas(
  app: Application,
  hexSize: number,
  zoneRadius: number,
): GameAtlas {
  const hexPad = Math.ceil(hexSize + 4);

  // 1. Ядро (полный flat-top гекс с внутренним шестиугольником).
  const outer = flatTopHexVertices(hexSize - 1.0).flat();
  const inner = flatTopHexVertices(hexSize * 0.55).flat();
  const coreG = new Graphics()
    .poly(outer, true)
    .fill({ color: 0xffffff, alpha: 0.92 })
    .stroke({ width: 2.2, color: 0x0b0f17, alignment: 1 })
    .poly(inner, true)
    .fill({ color: 0x0b0f17, alpha: 0.35 })
    .stroke({ width: 1.6, color: 0xffffff, alpha: 0.85 });
  const core = bakeCentered(app, coreG, hexPad);

  // 2. Три ромба Генератора Ур. 1 и Ур. 2.
  const rhombusLv1: readonly [Texture, Texture, Texture] = [
    bakeRhombus(app, hexSize, 0, false),
    bakeRhombus(app, hexSize, 1, false),
    bakeRhombus(app, hexSize, 2, false),
  ];
  const rhombusLv2: readonly [Texture, Texture, Texture] = [
    bakeRhombus(app, hexSize, 0, true),
    bakeRhombus(app, hexSize, 1, true),
    bakeRhombus(app, hexSize, 2, true),
  ];

  // 2b. Турель (Автопушка Ур. 1 и Ур. 2): полный гекс-основание + круглая башня + ствол(ы).
  const turretLv1G = new Graphics()
    .poly(outer, true)
    .fill({ color: 0xffffff, alpha: 0.82 })
    .stroke({ width: 2.0, color: 0x0b0f17, alignment: 1 })
    .circle(0, 0, hexSize * 0.44)
    .fill({ color: 0x0b0f17, alpha: 0.45 })
    .stroke({ width: 1.8, color: 0xffffff, alpha: 0.9 })
    .rect(hexSize * 0.12, -3.0, hexSize * 0.62, 6.0)
    .fill({ color: 0xffffff, alpha: 1.0 })
    .stroke({ width: 1.2, color: 0x0b0f17 });
  const turretLv1 = bakeCentered(app, turretLv1G, hexPad);

  const turretLv2G = new Graphics()
    .poly(outer, true)
    .fill({ color: 0xffffff, alpha: 0.96 })
    .stroke({ width: 2.6, color: 0x0b0f17, alignment: 1 })
    .circle(0, 0, hexSize * 0.48)
    .fill({ color: 0x0b0f17, alpha: 0.55 })
    .stroke({ width: 2.2, color: 0xffffff, alpha: 1.0 })
    .rect(hexSize * 0.1, -6.5, hexSize * 0.66, 4.5)
    .fill({ color: 0xffffff, alpha: 1.0 })
    .stroke({ width: 1.1, color: 0x0b0f17 })
    .rect(hexSize * 0.1, 2.0, hexSize * 0.66, 4.5)
    .fill({ color: 0xffffff, alpha: 1.0 })
    .stroke({ width: 1.1, color: 0x0b0f17 });
  const turretLv2 = bakeCentered(app, turretLv2G, hexPad);

  // 2c. Снаряд Автопушки (горизонтальный трассер, поворачивается по `angle`).
  const projG = new Graphics()
    .roundRect(-7, -2.2, 14, 4.4, 2.2)
    .fill({ color: 0xffffff, alpha: 1.0 });
  const projectile = bakeCentered(app, projG, 10);

  // 2d. Кольцо-прицел активного фокуса (рисуется поверх вражеского здания).
  const focusR = hexSize * 0.72;
  const focusG = new Graphics()
    .circle(0, 0, focusR)
    .stroke({ width: 2.4, color: 0xef4444, alpha: 0.92 })
    .moveTo(-focusR - 5, 0)
    .lineTo(-focusR + 5, 0)
    .moveTo(focusR - 5, 0)
    .lineTo(focusR + 5, 0)
    .moveTo(0, -focusR - 5)
    .lineTo(0, -focusR + 5)
    .moveTo(0, focusR - 5)
    .lineTo(0, focusR + 5)
    .stroke({ width: 2.2, color: 0xfef2f2, alpha: 0.9 });
  const focusRing = bakeCentered(app, focusG, Math.ceil(focusR + 8));

  // 2e. Белый квадрат 4×4 для батча полосок HP (без перерисовки Graphics на кадре).
  const hpPixG = new Graphics().rect(0, 0, 4, 4).fill({ color: 0xffffff, alpha: 1.0 });
  const hpPixel = app.renderer.generateTexture({
    target: hpPixG,
    frame: new Rectangle(0, 0, 4, 4),
    resolution: 1,
  });
  hpPixG.destroy();

  // 3. Кольцо зоны застройки вокруг Ядра.
  const zonePad = Math.ceil(zoneRadius + 6);
  const zoneG = new Graphics()
    .circle(0, 0, zoneRadius)
    .stroke({ width: 1.8, color: 0xffffff, alpha: 0.35 });
  const zoneRing = bakeCentered(app, zoneG, zonePad);

  // 4. Аура стартового щита неуязвимости Ядра.
  const shieldRadius = zoneRadius + 5;
  const shieldPad = Math.ceil(shieldRadius + 8);
  const shieldG = new Graphics()
    .circle(0, 0, shieldRadius)
    .fill({ color: 0x38bdf8, alpha: 0.1 })
    .stroke({ width: 3.0, color: 0x7dd3fc, alpha: 0.7 });
  const shield = bakeCentered(app, shieldG, shieldPad);

  return {
    core,
    rhombusLv1,
    rhombusLv2,
    turretLv1,
    turretLv2,
    projectile,
    focusRing,
    hpPixel,
    zoneRing,
    shield,
  };
}
