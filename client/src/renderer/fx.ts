/**
 * Боевые и тактические эффекты PixiJS v8 (`fx.ts`) в палитре прототипа:
 * - трассеры `hitscan` (Пулемёт / Плазма + сплеш / Осадная с белым лучом / Стрелок);
 * - рывок и искры при `MeleeHit` (по предвычисленному `dir_rad` из Rust);
 * - купола щитов и зарядка/превью телепорта;
 * - отдельная функция `drawAttractors` для PvE-Аттракторов и их телеграфов.
 */
import type { Graphics } from "pixi.js";
import type {
  ArenaConfigView,
  AttractorView,
  CrystalView,
  DroneView,
  EnemyTeleportView,
  HitscanShotView,
  MeleeHitView,
  RewardBurstView,
  ShieldView,
  TeleportView,
} from "../wasm-pkg/stratio_wasm";
import { ATTRACTOR_RING_COLORS_HEX, getPlayerTheme } from "./palette";
import {
  drawDashedCircle,
  drawDashedSegment,
  drawHpBar,
  drawProgressArc,
  regularPoly,
} from "./primitives";
import type { SpritePool, TextureCache } from "./sprites";

interface Tracer {
  fromX: number;
  fromY: number;
  toX: number;
  toY: number;
  weaponType: number;
  ttl: number;
  maxTtl: number;
}

interface SplashBurst {
  x: number;
  y: number;
  radius: number;
  color: number;
  ttl: number;
  maxTtl: number;
}

interface MeleePulse {
  dx: number;
  dy: number;
  ttl: number;
  maxTtl: number;
}

interface ImpactSpark {
  x: number;
  y: number;
  angle: number;
  ttl: number;
  maxTtl: number;
}

/** Двухфазная экранная частица награды: сначала «выпадает» и зависает, затем по дуге летит в HUD. */
interface HudParticle {
  originX: number;
  originY: number;
  dropX: number;
  dropY: number;
  arcCtrlX: number;
  arcCtrlY: number;
  endX: number;
  endY: number;
  kind: number;
  age: number;
  dropDuration: number;
  flyDuration: number;
  size: number;
}

const WEAPON_STYLES: ReadonlyArray<{ color: number; width: number }> = [
  { color: 0xe8c584, width: 1.8 }, // 0: Пулемёт
  { color: 0x38bdf8, width: 3.2 }, // 1: Плазма
  { color: 0x93c5fd, width: 5.5 }, // 2: Осадная
  { color: 0xe09f5a, width: 1.6 }, // 3: Стрелок
];

/** Рисует разрушаемые PvE-Аттракторы (маяки-ромбы) над туманом войны, их волны по кольцу и таймеры подготовки. */
export function drawAttractors(
  g: Graphics,
  attractors: ReadonlyArray<AttractorView>,
  arena: ArenaConfigView,
  animTime: number,
  camCenterX: number,
  camCenterY: number,
  viewDiag: number,
): void {
  const waveCullMargin = viewDiag * 0.65;
  for (const a of attractors) {
    const color = ATTRACTOR_RING_COLORS_HEX[a.ring] ?? ATTRACTOR_RING_COLORS_HEX[0];
    const isTelegraph = a.telegraph_progress > 0;
    const [rInner, rOuter] =
      a.ring === 0
        ? [0, arena.ring1_radius]
        : a.ring === 1
          ? [arena.ring1_radius, arena.ring2_radius]
          : [arena.ring2_radius, arena.map_radius];

    // Одна спокойная волна на маяк с детерминированным сдвигом фазы по `a.id` и отсечением вне экрана.
    const period = isTelegraph ? 4.0 : 6.0;
    const maxWaveR = isTelegraph ? 2200 : 2600;
    const phase = (((animTime / period) + a.id * 0.37) % 1 + 1) % 1;
    const waveR = phase * maxWaveR;
    const distToCam = Math.hypot(a.x - camCenterX, a.y - camCenterY);
    if (waveR >= 4 && Math.abs(distToCam - waveR) <= waveCullMargin) {
      const mainFade = Math.pow(1 - phase, 2.2);
      const mainAlpha = mainFade * (isTelegraph ? 0.72 : 0.52);
      const mainWidth = (isTelegraph ? 3.8 : 3.0) * (1 + phase * 1.1);
      const haloFade = Math.pow(1 - phase, 1.7);
      const haloAlpha = haloFade * (isTelegraph ? 0.24 : 0.17);
      const haloWidth = (isTelegraph ? 12 : 10) + phase * (isTelegraph ? 34 : 28);
      if (haloAlpha > 0.008) {
        drawRingClippedWave(g, a.x, a.y, waveR, rInner, rOuter, haloWidth, color, haloAlpha);
      }
      if (mainAlpha > 0.008) {
        drawRingClippedWave(g, a.x, a.y, waveR, rInner, rOuter, mainWidth, color, mainAlpha);
      }
    }

    if (isTelegraph) {
      const outerDiamond = regularPoly(a.x, a.y, a.radius, 4, -Math.PI / 2);
      const innerDiamond = regularPoly(
        a.x,
        a.y,
        Math.max(4, a.radius * a.telegraph_progress),
        4,
        -Math.PI / 2,
      );
      g.poly(outerDiamond)
        .fill({ color: 0x0e1013, alpha: 0.55 })
        .stroke({ width: 2.5, color, alpha: 0.65 });
      g.poly(innerDiamond).fill({ color, alpha: 0.24 });

      // Тёмный трек и дуга-таймер вокруг маяка (без Graphics.arc()).
      g.circle(a.x, a.y, a.radius * 1.4).stroke({ width: 3.5, color: 0x0e1013, alpha: 0.72 });
      drawProgressArc(g, a.x, a.y, a.radius * 1.4, a.telegraph_progress, 3, color, 0.9);
    } else {
      const breath = 1 + 0.045 * Math.sin(animTime * 2.4);
      const outerDiamond = regularPoly(a.x, a.y, a.radius * breath, 4, -Math.PI / 2);
      const coreDiamond = regularPoly(a.x, a.y, a.radius * 0.45, 4, -Math.PI / 2);

      g.poly(outerDiamond).stroke({ width: 5.5, color: 0x0e1013, alpha: 0.88 });
      g.poly(outerDiamond)
        .fill({ color, alpha: 0.38 })
        .stroke({ width: 3, color, alpha: 0.95 });
      g.poly(coreDiamond).fill({ color: 0xffffff, alpha: 0.88 });

      drawHpBar(g, a.x, a.y - a.radius - 12, a.radius * 2.1, 5, a.hp_ratio, color, 0x0f172a, 0.85);
    }
  }
}

/** Рисует компактный маркер (ромб + шеврон) ближайшего маяка на краю экрана вне границ HUD. */
export function drawNearestBeaconIndicator(
  g: Graphics,
  attractors: ReadonlyArray<AttractorView>,
  offsetX: number,
  offsetY: number,
  zoom: number,
  screenW: number,
  screenH: number,
  animTime: number,
): void {
  if (attractors.length === 0) {
    return;
  }

  const cx = screenW * 0.5;
  const cy = screenH * 0.5;
  let nearest: AttractorView | null = null;
  let bestDistSq = Infinity;
  let nearestSx = 0;
  let nearestSy = 0;

  for (const a of attractors) {
    const sx = a.x * zoom + offsetX;
    const sy = a.y * zoom + offsetY;
    const dx = sx - cx;
    const dy = sy - cy;
    const distSq = dx * dx + dy * dy;
    if (distSq < bestDistSq) {
      bestDistSq = distSq;
      nearest = a;
      nearestSx = sx;
      nearestSy = sy;
    }
  }

  if (!nearest) {
    return;
  }

  // Если маяк уже в пределах экрана — маркер не нужен.
  if (
    nearestSx >= 24 &&
    nearestSx <= screenW - 24 &&
    nearestSy >= 24 &&
    nearestSy <= screenH - 24
  ) {
    return;
  }

  const dx = nearestSx - cx;
  const dy = nearestSy - cy;
  const padX = screenW <= 760 ? 46 : 28;
  const padTop = 76;
  const padBottom = 156;
  const minX = padX;
  const maxX = Math.max(padX, screenW - padX);
  const minY = padTop;
  const maxY = Math.max(padTop, screenH - padBottom);

  // Проецируем луч из центра экрана к маяку на прямоугольник безопасной зоны HUD.
  let tMin = Infinity;
  if (dx > 0.001) tMin = Math.min(tMin, (maxX - cx) / dx);
  else if (dx < -0.001) tMin = Math.min(tMin, (minX - cx) / dx);
  if (dy > 0.001) tMin = Math.min(tMin, (maxY - cy) / dy);
  else if (dy < -0.001) tMin = Math.min(tMin, (minY - cy) / dy);
  if (!Number.isFinite(tMin) || tMin <= 0) {
    return;
  }

  const ix = Math.max(minX, Math.min(maxX, cx + dx * tMin));
  const iy = Math.max(minY, Math.min(maxY, cy + dy * tMin));
  const ang = Math.atan2(dy, dx);
  const cos = Math.cos(ang);
  const sin = Math.sin(ang);
  const color = ATTRACTOR_RING_COLORS_HEX[nearest.ring] ?? ATTRACTOR_RING_COLORS_HEX[0];
  const alpha =
    nearest.telegraph_progress > 0 ? 0.55 + 0.45 * Math.abs(Math.sin(animTime * 4.0)) : 0.95;

  const diamond = regularPoly(ix, iy, 7, 4, -Math.PI / 2);
  g.poly(diamond)
    .fill({ color: 0x0e1013, alpha: alpha * 0.9 })
    .stroke({ width: 3.5, color: 0x0e1013, alpha: alpha * 0.9 });
  g.poly(diamond)
    .fill({ color, alpha: alpha * 0.85 })
    .stroke({ width: 1.8, color: 0xffffff, alpha: alpha * 0.9 });

  // Наружная стрелка-шеврон в направлении маяка на расстоянии 10 px от центра ромба.
  const tipX = ix + cos * 15;
  const tipY = iy + sin * 15;
  const baseX = ix + cos * 10;
  const baseY = iy + sin * 10;
  const px = -sin * 5;
  const py = cos * 5;
  g.moveTo(baseX + px, baseY + py)
    .lineTo(tipX, tipY)
    .lineTo(baseX - px, baseY - py)
    .stroke({ width: 3.5, color: 0x0e1013, alpha: alpha * 0.85, cap: "round", join: "round" });
  g.moveTo(baseX + px, baseY + py)
    .lineTo(tipX, tipY)
    .lineTo(baseX - px, baseY - py)
    .stroke({ width: 2, color, alpha, cap: "round", join: "round" });
}

/** Рисует тактические шкалы-линейки одноручного зума по краям экрана (только на ширине `<= 760 px`). */
export function drawEdgeZoomRulers(
  g: Graphics,
  zoom: number,
  activeSide: number,
  viewW: number,
  viewH: number,
): void {
  if (viewW > 760) {
    return;
  }

  const cy = Math.max(150, Math.min(Math.max(150, viewH - 190), viewH * 0.48));
  const halfH = 56;
  const minZoom = Math.min(0.85, Math.max(0.28, Math.hypot(viewW, viewH) / 4000));
  const scrollPx = (Math.log(Math.max(minZoom, zoom)) / Math.log(1.85 / minZoom)) * 160;
  const step = 10;
  const offset = ((scrollPx % step) + step) % step;
  const baseIdx = Math.floor(scrollPx / step);
  const minI = Math.ceil((offset - halfH) / step);
  const maxI = Math.floor((offset + halfH) / step);

  for (const side of [-1, 1]) {
    const isActive = activeSide === side;
    const isDimmed = activeSide !== 0 && !isActive;
    const baseAlpha = isActive ? 0.88 : isDimmed ? 0.14 : 0.42;
    const edgeX = side < 0 ? 4 : viewW - 4;
    const dir = side < 0 ? 1 : -1;

    g.moveTo(edgeX, cy - halfH * 0.85)
      .lineTo(edgeX, cy + halfH * 0.85)
      .stroke({ width: 1, color: 0xe2e6ed, alpha: isActive ? 0.32 : isDimmed ? 0.06 : 0.14 });

    for (let i = minI; i <= maxI; i += 1) {
      const y = cy + (i * step - offset);
      const t = Math.abs(y - cy) / halfH;
      const alpha = baseAlpha * Math.max(0, 1 - Math.pow(t, 2.4));
      if (alpha < 0.02) {
        continue;
      }
      const tickIdx = baseIdx + i;
      const isMajor = Math.abs(tickIdx % 5) === 0;
      const len = isActive ? (isMajor ? 15 : 9) : isMajor ? 12 : 7;
      g.moveTo(edgeX, y)
        .lineTo(edgeX + dir * len, y)
        .stroke({ width: isMajor ? 2 : 1.5, color: 0xe2e6ed, alpha });
    }

    const pointerLen = isActive ? 17 : 14;
    const pointerWidth = isActive ? 2.5 : 2;
    const pointerAlpha = isActive ? 0.96 : isDimmed ? 0.2 : 0.72;
    g.moveTo(edgeX, cy)
      .lineTo(edgeX + dir * pointerLen, cy)
      .stroke({ width: pointerWidth, color: 0x8ab4f8, alpha: pointerAlpha });
  }
}

/**
 * Рисует круговую волну радиуса `radius` с точной аналитической обрезкой по кольцу `[rInner, rOuter]`
 * вокруг центра карты `(0, 0)` (без `.arc()` и без «лесенки» на границах).
 */
function drawRingClippedWave(
  g: Graphics,
  cx: number,
  cy: number,
  radius: number,
  rInner: number,
  rOuter: number,
  width: number,
  color: number,
  alpha: number,
): void {
  const d = Math.hypot(cx, cy);
  if (
    radius <= 0.5 ||
    d - radius >= rOuter ||
    radius - d >= rOuter ||
    (rInner > 0 && d + radius <= rInner)
  ) {
    return;
  }

  let arcs: Array<[number, number]>;
  if (d < 1e-4) {
    if (radius < rInner || radius > rOuter) {
      return;
    }
    arcs = [[0, Math.PI * 2]];
  } else {
    const phi = Math.atan2(cy, cx);
    const denom = 2 * d * radius;
    const rawMin = (rInner * rInner - d * d - radius * radius) / denom;
    const rawMax = (rOuter * rOuter - d * d - radius * radius) / denom;
    if (rawMin > 1 || rawMax < -1) {
      return;
    }
    const cMin = Math.max(-1, rawMin);
    const cMax = Math.min(1, rawMax);
    const deltaMin = Math.acos(cMax);
    const deltaMax = Math.acos(cMin);

    if (deltaMin <= 1e-6 && deltaMax >= Math.PI - 1e-6) {
      arcs = [[phi, phi + Math.PI * 2]];
    } else if (deltaMin <= 1e-6) {
      arcs = [[phi - deltaMax, phi + deltaMax]];
    } else if (deltaMax >= Math.PI - 1e-6) {
      arcs = [[phi + deltaMin, phi + Math.PI * 2 - deltaMin]];
    } else {
      arcs = [
        [phi + deltaMin, phi + deltaMax],
        [phi - deltaMax, phi - deltaMin],
      ];
    }
  }

  let drewAny = false;
  for (const [a0, a1] of arcs) {
    const span = a1 - a0;
    if (span <= 1e-4) {
      continue;
    }
    const segs = Math.max(8, Math.min(160, Math.ceil((span * radius) / 18)));
    g.moveTo(cx + Math.cos(a0) * radius, cy + Math.sin(a0) * radius);
    for (let i = 1; i <= segs; i += 1) {
      const ang = a0 + (span * i) / segs;
      g.lineTo(cx + Math.cos(ang) * radius, cy + Math.sin(ang) * radius);
    }
    drewAny = true;
  }
  if (drewAny) {
    g.stroke({ width, color, alpha, cap: "round", join: "round" });
  }
}

/** Рисует золотые кристаллы через `SpritePool` + `TextureCache`, а полоску HP — в `overlay`. */
export function drawCrystals(
  sprites: SpritePool,
  overlay: Graphics,
  textures: TextureCache,
  crystals: ReadonlyArray<CrystalView>,
  animTime: number,
): void {
  sprites.beginFrame();
  for (const c of crystals) {
    const baseR = c.is_large ? 18 : 12;
    const tex = textures.getOrCreate(c.is_large ? "crystal:1" : "crystal:0", c.is_large ? 32 : 24, (g) => {
      drawCrystalTexture(g, baseR, c.is_large);
    });
    const angle = (c.id * 2.399963) % (Math.PI * 2);
    const pulse = 0.5 + 0.5 * Math.sin(animTime * 2.4 + c.id * 0.7);
    const scale = c.radius / baseR;
    sprites.acquire(tex, c.x, c.y, angle, scale, 0.88 + 0.12 * pulse);

    if (c.hp_ratio < 0.999) {
      drawHpBar(overlay, c.x, c.y - c.radius - 7, c.radius * 2.2, 3, c.hp_ratio, 0xfbbf24, 0x0f172a, 0.85);
    }
  }
  sprites.endFrame();
}

function drawCrystalTexture(g: Graphics, r: number, isLarge: boolean): void {
  g.circle(0, 0, r * (isLarge ? 1.45 : 1.35)).fill({
    color: 0xf59e0b,
    alpha: 0.12,
  });

  const rx = r * 0.72;
  const ry = r * 1.15;
  g.poly([0, -ry, rx, 0, 0, ry, -rx, 0])
    .fill({ color: 0xf59e0b, alpha: isLarge ? 0.34 : 0.28 })
    .stroke({ width: isLarge ? 2.0 : 1.5, color: 0xfcd34d, alpha: 0.94 });

  const ir = isLarge ? 0.52 : 0.44;
  g.poly([0, -ry * ir, rx * ir, 0, 0, ry * ir, -rx * ir, 0]).fill({
    color: 0xfef3c7,
    alpha: 0.9,
  });
}

function drawTeleportPrep(
  g: Graphics,
  x: number,
  y: number,
  ringR: number,
  timeSec: number,
  accentColor: number,
): void {
  // Пульсирующая мягкая фиолетовая заливка зоны базы.
  const pulseAlpha = 0.06 + 0.05 * (0.5 + 0.5 * Math.sin(timeSec * 4.5));
  g.circle(x, y, ringR).fill({ color: 0xbaa5e0, alpha: pulseAlpha });

  // Плавно вращающееся внешнее пунктирное кольцо (ломаными, без Graphics.arc).
  const dashPx = 12;
  const gapPx = 8;
  const step = dashPx + gapPx;
  const count = Math.max(12, Math.round((Math.PI * 2 * ringR) / step));
  const arcStep = (Math.PI * 2) / count;
  const dashArc = arcStep * (dashPx / step);
  const segs = Math.max(1, Math.ceil(dashArc / 0.25));
  const rotOffset = timeSec * 0.7;
  for (let i = 0; i < count; i += 1) {
    const a0 = rotOffset + i * arcStep;
    g.moveTo(x + Math.cos(a0) * ringR, y + Math.sin(a0) * ringR);
    for (let s = 1; s <= segs; s += 1) {
      const a = a0 + (dashArc * s) / segs;
      g.lineTo(x + Math.cos(a) * ringR, y + Math.sin(a) * ringR);
    }
  }
  g.stroke({ width: 2.4, color: 0xbaa5e0, alpha: 0.78, join: "round" });

  // Стягивающаяся к центру кольцо-волна.
  const phase = (timeSec * 0.85) % 1;
  const innerR = ringR * (1 - 0.55 * phase);
  g.circle(x, y, innerR).stroke({
    width: 1.8,
    color: accentColor,
    alpha: (1 - phase) * 0.5,
  });
}

export class FxState {
  private readonly tracers: Tracer[] = [];
  private readonly splashes: SplashBurst[] = [];
  private readonly meleePulses = new Map<number, MeleePulse>();
  private readonly sparks: ImpactSpark[] = [];
  private readonly hudParticles: HudParticle[] = [];
  private energyTarget: [number, number] | null = null;
  private essenceTarget: [number, number] | null = null;
  private elapsedSec = 0;

  /** Сбрасывает кэш экранных координат HUD-счётчиков (на `resize` и повторном показе HUD). */
  invalidateHudTargets(): void {
    this.energyTarget = null;
    this.essenceTarget = null;
  }

  /** Очищает все эфемерные частицы и импульсы при разрыве соединения/перезаходе. */
  reset(): void {
    this.tracers.length = 0;
    this.splashes.length = 0;
    this.meleePulses.clear();
    this.sparks.length = 0;
    this.hudParticles.length = 0;
  }

  /** Создаёт золотые (`kind = 0`) или красные (`kind = 1`) частицы: выпадение → пауза → плавная дуга в HUD. */
  pushRewardBursts(
    bursts: ReadonlyArray<RewardBurstView>,
    offsetX: number,
    offsetY: number,
    zoom: number,
    canvasRect: DOMRect,
  ): void {
    if (bursts.length === 0) {
      return;
    }
    if (!this.energyTarget) {
      const measured = readHudTarget("hud-energy", canvasRect);
      if (measured) this.energyTarget = measured;
    }
    if (!this.essenceTarget) {
      const measured = readHudTarget("hud-essence", canvasRect);
      if (measured) this.essenceTarget = measured;
    }
    const energyTarget: [number, number] = this.energyTarget ?? [80, 26];
    const essenceTarget: [number, number] = this.essenceTarget ?? [185, 26];

    for (const b of bursts) {
      const originX = offsetX + b.x * zoom;
      const originY = offsetY + b.y * zoom;
      const [endX, endY] = b.kind === 1 ? essenceTarget : energyTarget;
      const count = Math.max(3, Math.min(8, Math.round(b.amount / 16)));
      for (let i = 0; i < count; i += 1) {
        if (this.hudParticles.length >= 160) {
          this.hudParticles.shift();
        }
        const spreadAngle = (Math.PI * 2 * i) / count + (Math.random() - 0.5) * 0.6;
        const spreadDist = 28 + Math.random() * 44;
        const dropX = originX + Math.cos(spreadAngle) * spreadDist;
        const dropY = originY + Math.sin(spreadAngle) * spreadDist;

        // Боковое смещение контрольной точки для плавной дуги к HUD.
        const midX = (dropX + endX) * 0.5;
        const midY = (dropY + endY) * 0.5;
        const dx = endX - dropX;
        const dy = endY - dropY;
        const dist = Math.hypot(dx, dy) || 1;
        const bend = ((i % 2 === 0 ? 1 : -1) * (0.14 + Math.random() * 0.14)) * Math.min(dist, 420);

        this.hudParticles.push({
          originX,
          originY,
          dropX,
          dropY,
          arcCtrlX: midX - (dy / dist) * bend,
          arcCtrlY: midY + (dx / dist) * bend,
          endX,
          endY,
          kind: b.kind,
          age: 0,
          dropDuration: 0.34 + Math.random() * 0.14,
          flyDuration: 0.78 + Math.random() * 0.28,
          size: 3.0 + Math.random() * 1.8,
        });
      }
    }
  }

  pushHitscanShots(shots: ReadonlyArray<HitscanShotView>): void {
    for (const s of shots) {
      const maxTtl = s.weapon_type === 2 ? 0.24 : 0.13;
      this.tracers.push({
        fromX: s.from_x,
        fromY: s.from_y,
        toX: s.to_x,
        toY: s.to_y,
        weaponType: s.weapon_type,
        ttl: maxTtl,
        maxTtl,
      });
      if (s.splash_radius > 0) {
        this.splashes.push({
          x: s.to_x,
          y: s.to_y,
          radius: s.splash_radius,
          color: (WEAPON_STYLES[s.weapon_type] ?? WEAPON_STYLES[1]).color,
          ttl: 0.30,
          maxTtl: 0.30,
        });
      }
    }
  }

  pushMeleeHits(hits: ReadonlyArray<MeleeHitView>, drones: ReadonlyArray<DroneView>): void {
    for (const h of hits) {
      const angle = h.dir_rad;
      this.meleePulses.set(h.drone_id, {
        dx: Math.cos(angle) * 7,
        dy: Math.sin(angle) * 7,
        ttl: 0.12,
        maxTtl: 0.12,
      });
      const drone = drones.find((d) => d.id === h.drone_id);
      if (drone) {
        this.sparks.push({
          x: drone.x + Math.cos(angle) * 10,
          y: drone.y + Math.sin(angle) * 10,
          angle,
          ttl: 0.16,
          maxTtl: 0.16,
        });
      }
    }
  }

  step(dtSec: number): Map<number, [number, number]> {
    this.elapsedSec += dtSec;
    for (let i = this.tracers.length - 1; i >= 0; i -= 1) {
      this.tracers[i].ttl -= dtSec;
      if (this.tracers[i].ttl <= 0) {
        this.tracers.splice(i, 1);
      }
    }
    for (let i = this.splashes.length - 1; i >= 0; i -= 1) {
      this.splashes[i].ttl -= dtSec;
      if (this.splashes[i].ttl <= 0) {
        this.splashes.splice(i, 1);
      }
    }
    for (let i = this.sparks.length - 1; i >= 0; i -= 1) {
      this.sparks[i].ttl -= dtSec;
      if (this.sparks[i].ttl <= 0) {
        this.sparks.splice(i, 1);
      }
    }
    for (let i = this.hudParticles.length - 1; i >= 0; i -= 1) {
      const p = this.hudParticles[i];
      p.age += dtSec;
      if (p.age >= p.dropDuration + p.flyDuration) {
        this.hudParticles.splice(i, 1);
      }
    }

    const offsets = new Map<number, [number, number]>();
    for (const [id, pulse] of this.meleePulses) {
      pulse.ttl -= dtSec;
      if (pulse.ttl <= 0) {
        this.meleePulses.delete(id);
      } else {
        const k = pulse.ttl / pulse.maxTtl;
        offsets.set(id, [pulse.dx * k, pulse.dy * k]);
      }
    }
    return offsets;
  }

  draw(
    g: Graphics,
    shields: ReadonlyArray<ShieldView>,
    tp: TeleportView | null | undefined,
    enemyTeleports: ReadonlyArray<EnemyTeleportView>,
    visionCircles: ReadonlyArray<number>,
  ): void {
    // 1. Купола щитов с тёмным треком и убывающей дугой времени (`-π/2`).
    for (const s of shields) {
      const color = s.is_mine
        ? s.is_upgrade
          ? 0xe8c584
          : 0xa8c7fa
        : getPlayerTheme(false, s.color_id).accent;
      g.circle(s.x, s.y, s.radius)
        .fill({ color, alpha: 0.06 })
        .stroke({ width: 4.6, color: 0x0e1013, alpha: 0.55 });
      if (s.ratio > 0.01) {
        drawProgressArc(g, s.x, s.y, s.radius, s.ratio, 3, color, 0.88);
      }
    }

    // 2. Гиперпрыжок: в прицеле — круги обзора + пунктирный контур базы; при зарядке — дуги на старте и цели.
    if (tp) {
      const color = tp.valid ? 0xbaa5e0 : 0xf28b82;
      const ringR = Math.max(36, tp.zone_radius);
      if (tp.progress <= 0.01) {
        drawTeleportPrep(g, tp.from_x, tp.from_y, ringR, this.elapsedSec, 0xbaa5e0);
        for (let i = 0; i + 2 < visionCircles.length; i += 3) {
          drawDashedCircle(
            g,
            visionCircles[i],
            visionCircles[i + 1],
            visionCircles[i + 2],
            14,
            10,
            1.6,
            0xbaa5e0,
            0.36,
          );
        }
        if (Math.hypot(tp.to_x - tp.from_x, tp.to_y - tp.from_y) > 1) {
          drawDashedSegment(g, tp.from_x, tp.from_y, tp.to_x, tp.to_y, 10, 8, 2, color, 0.65);
          drawDashedCircle(g, tp.to_x, tp.to_y, ringR, 12, 8, 2.4, color, 0.9);
        }
      } else {
        drawDashedSegment(g, tp.from_x, tp.from_y, tp.to_x, tp.to_y, 10, 8, 2.2, 0xbaa5e0, 0.72);
        g.circle(tp.from_x, tp.from_y, ringR).stroke({ width: 3.5, color: 0x0e1013, alpha: 0.5 });
        drawProgressArc(g, tp.from_x, tp.from_y, ringR, tp.progress, 3.2, 0xbaa5e0, 0.92);
        g.circle(tp.to_x, tp.to_y, ringR)
          .fill({ color: 0xbaa5e0, alpha: 0.14 * tp.progress })
          .stroke({ width: 3.5, color: 0x0e1013, alpha: 0.5 });
        drawProgressArc(g, tp.to_x, tp.to_y, ringR, tp.progress, 3.2, 0xbaa5e0, 0.92);
      }
    }

    for (const et of enemyTeleports) {
      const ringR = Math.max(36, et.zone_radius);
      const accent = getPlayerTheme(false, et.color_id).accent;
      if (et.progress <= 0.01) {
        drawTeleportPrep(g, et.x, et.y, ringR, this.elapsedSec, accent);
      } else {
        g.circle(et.x, et.y, ringR)
          .fill({ color: 0xbaa5e0, alpha: 0.08 + 0.18 * et.progress })
          .stroke({ width: 4.5, color: 0x0e1013, alpha: 0.65 });
        const innerR = ringR * (1 - 0.55 * et.progress);
        g.circle(et.x, et.y, innerR).stroke({
          width: 2.2,
          color: accent,
          alpha: 0.45 + 0.45 * et.progress,
        });
        drawProgressArc(g, et.x, et.y, ringR, et.progress, 3.8, 0xbaa5e0, 0.95);
      }
    }

    // 3. Трассеры `hitscan` в палитре прототипа.
    for (const t of this.tracers) {
      const alpha = Math.max(0, t.ttl / t.maxTtl);
      const style = WEAPON_STYLES[t.weaponType] ?? WEAPON_STYLES[0];
      g.moveTo(t.fromX, t.fromY)
        .lineTo(t.toX, t.toY)
        .stroke({ width: style.width, color: style.color, alpha });

      if (t.weaponType === 2) {
        g.moveTo(t.fromX, t.fromY)
          .lineTo(t.toX, t.toY)
          .stroke({ width: 2, color: 0xffffff, alpha: alpha * 0.92 });
      }
    }

    // 3b. Область поражения Плазмы по реальному `splash_radius`.
    for (const sp of this.splashes) {
      const progress = 1 - Math.max(0, sp.ttl / sp.maxTtl);
      const alpha = 1 - progress;
      const easeOut = 1 - Math.pow(1 - progress, 3);
      const r = sp.radius * (0.28 + 0.72 * easeOut);

      g.circle(sp.x, sp.y, r).fill({ color: sp.color, alpha: alpha * 0.20 });
      g.circle(sp.x, sp.y, r).stroke({
        width: 2.6 * (0.45 + 0.55 * alpha),
        color: sp.color,
        alpha: alpha * 0.90,
      });
      const coreR = sp.radius * (0.18 + 0.24 * easeOut);
      g.circle(sp.x, sp.y, coreR).fill({ color: 0xe0f2fe, alpha: alpha * alpha * 0.55 });
    }

    // 4. Искры контактного удара `MeleeHit`.
    for (const sp of this.sparks) {
      const alpha = Math.max(0, sp.ttl / sp.maxTtl);
      const spread = 6 + (1 - alpha) * 12;
      for (let i = -1; i <= 1; i += 1) {
        const a = sp.angle + i * 0.55;
        g.moveTo(sp.x, sp.y).lineTo(sp.x + Math.cos(a) * spread, sp.y + Math.sin(a) * spread);
      }
      g.stroke({ width: 2, color: 0xffd166, alpha });
    }
  }

  /** Рисует экранные частицы наград поверх тумана войны: выпадение (ease-out) → плавная дуга в HUD (ease-in-out). */
  drawHudParticles(g: Graphics): void {
    g.clear();
    for (const p of this.hudParticles) {
      let x: number;
      let y: number;
      let alpha = 1;
      let scale = 1;

      if (p.age < p.dropDuration) {
        // Фаза 1: вылетают из разрушенного объекта и быстро тормозят (ease-out cubic), чтобы их было видно.
        const raw = p.age / p.dropDuration;
        const t = 1 - Math.pow(1 - raw, 3);
        x = p.originX + (p.dropX - p.originX) * t;
        y = p.originY + (p.dropY - p.originY) * t;
        scale = 0.75 + 0.35 * t;
      } else {
        // Фаза 2: плавный старт и разгон по квадратичной кривой Безье прямо к счётчику HUD.
        const raw = Math.min(1, (p.age - p.dropDuration) / p.flyDuration);
        const t = raw * raw * (3 - 2 * raw); // smoothstep, мягче на старте и финише
        const inv = 1 - t;
        x = inv * inv * p.dropX + 2 * inv * t * p.arcCtrlX + t * t * p.endX;
        y = inv * inv * p.dropY + 2 * inv * t * p.arcCtrlY + t * t * p.endY;
        alpha = raw > 0.84 ? (1 - raw) / 0.16 : 1;
        scale = 1.1 - raw * 0.32;
      }

      const isEssence = p.kind === 1;
      const glowColor = isEssence ? 0xef4444 : 0xf59e0b;
      const coreColor = isEssence ? 0xfecaca : 0xfef3c7;
      const s = p.size * scale;

      g.circle(x, y, s * 2.0).fill({ color: glowColor, alpha: alpha * 0.25 });
      g.poly([x, y - s * 1.25, x + s, y, x, y + s * 1.25, x - s, y])
        .fill({ color: coreColor, alpha: alpha * 0.95 });
    }
  }
}

function readHudTarget(elementId: string, canvasRect: DOMRect): [number, number] | null {
  const el = document.getElementById(elementId);
  if (!el) {
    return null;
  }
  const rect = el.getBoundingClientRect();
  if (rect.width <= 0 && rect.height <= 0) {
    return null;
  }
  return [
    rect.left + rect.width * 0.5 - canvasRect.left,
    rect.top + rect.height * 0.5 - canvasRect.top,
  ];
}
