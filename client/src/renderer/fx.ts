/**
 * Боевые и тактические эффекты PixiJS v8 (`fx.ts`) в палитре прототипа:
 * - трассеры `hitscan` (Автопушка / Плазма + сплеш / Осадная с белым лучом / Стрелок);
 * - рывок и искры при `MeleeHit` (по предвычисленному `dir_rad` из Rust);
 * - купола щитов и зарядка/превью телепорта;
 * - отдельная функция `drawAttractors` для PvE-Аттракторов и их телеграфов.
 */
import type { Graphics } from "pixi.js";
import type {
  AttractorView,
  CrystalView,
  DroneView,
  HitscanShotView,
  MeleeHitView,
  RewardBurstView,
  ShieldView,
  TeleportView,
} from "../wasm-pkg/stratio_wasm";
import { ATTRACTOR_RING_COLORS_HEX } from "./palette";
import { drawDashedCircle, drawDashedSegment, drawHpBar, drawProgressArc } from "./primitives";

interface Tracer {
  fromX: number;
  fromY: number;
  toX: number;
  toY: number;
  weaponType: number;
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

/** Экранная частица награды (золото для Энергии, красный для Эссенции), летящая к HUD-счётчику. */
interface HudParticle {
  startX: number;
  startY: number;
  ctrlX: number;
  ctrlY: number;
  endX: number;
  endY: number;
  kind: number;
  age: number;
  duration: number;
  size: number;
}

const WEAPON_STYLES: ReadonlyArray<{ color: number; width: number }> = [
  { color: 0xe8c584, width: 1.8 }, // 0: Автопушка
  { color: 0x38bdf8, width: 3.2 }, // 1: Плазма
  { color: 0x93c5fd, width: 5.5 }, // 2: Осадная
  { color: 0xe09f5a, width: 1.6 }, // 3: Стрелок
];

/** Рисует разрушаемые PvE-Аттракторы и их 20-секундные телеграфы в переданный `Graphics`. */
export function drawAttractors(g: Graphics, attractors: ReadonlyArray<AttractorView>): void {
  for (const a of attractors) {
    const color = ATTRACTOR_RING_COLORS_HEX[a.ring] ?? ATTRACTOR_RING_COLORS_HEX[0];
    if (a.telegraph_progress > 0) {
      g.circle(a.x, a.y, a.radius * 1.45)
        .stroke({ width: 2.5, color, alpha: 0.75 })
        .circle(a.x, a.y, Math.max(4, a.radius * a.telegraph_progress))
        .fill({ color, alpha: 0.28 })
        .stroke({ width: 2, color: 0xffffff, alpha: 0.65 });
    } else {
      g.circle(a.x, a.y, a.radius)
        .fill({ color, alpha: 0.35 })
        .stroke({ width: 3.5, color, alpha: 0.95 })
        .circle(a.x, a.y, a.radius * 0.48)
        .fill({ color: 0xffffff, alpha: 0.85 });

      drawHpBar(g, a.x, a.y - a.radius - 12, a.radius * 2.1, 5, a.hp_ratio, color, 0x0f172a, 0.85);
    }
  }
}

/** Рисует драгоценные гранёные золотые кристаллы (мелкие и редкие большие кластеры) с бликами и HP. */
export function drawCrystals(
  g: Graphics,
  crystals: ReadonlyArray<CrystalView>,
  animTime: number,
): void {
  for (const c of crystals) {
    const r = c.radius;
    const baseAngle = (c.id * 2.399963) % (Math.PI * 2);
    const pulse = 0.5 + 0.5 * Math.sin(animTime * 2.6 + c.id * 0.7);

    // Мягкий золотой ореол под кристаллом.
    g.circle(c.x, c.y, r * (c.is_large ? 1.55 : 1.38))
      .fill({ color: 0xf59e0b, alpha: 0.1 + pulse * 0.07 });

    // У крупного кристалла — пара боковых отростков-граней для эффекта драгоценного кластера.
    if (c.is_large) {
      drawCrystalShard(g, c.x, c.y, r * 0.68, baseAngle + 1.05, r * 0.36, -r * 0.12);
      drawCrystalShard(g, c.x, c.y, r * 0.62, baseAngle - 1.15, -r * 0.34, r * 0.14);
    }

    drawCrystalShard(g, c.x, c.y, r, baseAngle, 0, 0);

    // Искра блика на верхней грани.
    const glintA = baseAngle - Math.PI * 0.35;
    const gx = c.x + Math.cos(glintA) * r * 0.36;
    const gy = c.y + Math.sin(glintA) * r * 0.36;
    const glintR = (c.is_large ? 2.8 : 1.9) * (0.75 + pulse * 0.45);
    g.circle(gx, gy, glintR).fill({ color: 0xffffff, alpha: 0.72 + pulse * 0.25 });

    if (c.hp_ratio < 0.999) {
      drawHpBar(g, c.x, c.y - r - 9, r * 2.1, 3.5, c.hp_ratio, 0xfbbf24, 0x0f172a, 0.85);
    }
  }
}

function drawCrystalShard(
  g: Graphics,
  cx: number,
  cy: number,
  r: number,
  angle: number,
  offX: number,
  offY: number,
): void {
  const cos = Math.cos(angle);
  const sin = Math.sin(angle);
  const ox = cx + offX * cos - offY * sin;
  const oy = cy + offX * sin + offY * cos;
  const pt = (lx: number, ly: number): [number, number] => [
    ox + lx * cos - ly * sin,
    oy + lx * sin + ly * cos,
  ];

  // Вытянутый 6-гранный силуэт драгоценного кристалла.
  const [t0x, t0y] = pt(0, -r * 1.18);
  const [r1x, r1y] = pt(r * 0.68, -r * 0.36);
  const [r2x, r2y] = pt(r * 0.56, r * 0.54);
  const [b0x, b0y] = pt(0, r * 1.05);
  const [l2x, l2y] = pt(-r * 0.56, r * 0.54);
  const [l1x, l1y] = pt(-r * 0.68, -r * 0.36);
  const [mx, my] = pt(0, -r * 0.08);

  // Основное тело + контур.
  g.poly([t0x, t0y, r1x, r1y, r2x, r2y, b0x, b0y, l2x, l2y, l1x, l1y])
    .fill({ color: 0xf59e0b, alpha: 0.95 })
    .stroke({ width: 1.4, color: 0xfef08a, alpha: 0.92 });

  // Светлая верхне-левая грань (отражение света).
  g.poly([t0x, t0y, mx, my, l1x, l1y]).fill({ color: 0xfef3c7, alpha: 0.85 });
  // Тёплая верхне-правая грань.
  g.poly([t0x, t0y, r1x, r1y, mx, my]).fill({ color: 0xfcd34d, alpha: 0.8 });
  // Глубокая нижне-правая теневая грань.
  g.poly([mx, my, r1x, r1y, r2x, r2y, b0x, b0y]).fill({ color: 0xb45309, alpha: 0.72 });
  // Внутренний центральный блик.
  g.moveTo(t0x, t0y)
    .lineTo(mx, my)
    .lineTo(b0x, b0y)
    .stroke({ width: 1, color: 0xfffbeb, alpha: 0.55 });
}

export class FxState {
  private readonly tracers: Tracer[] = [];
  private readonly meleePulses = new Map<number, MeleePulse>();
  private readonly sparks: ImpactSpark[] = [];
  private readonly hudParticles: HudParticle[] = [];

  /** Очищает все эфемерные частицы и импульсы при разрыве соединения/перезаходе. */
  reset(): void {
    this.tracers.length = 0;
    this.meleePulses.clear();
    this.sparks.length = 0;
    this.hudParticles.length = 0;
  }

  /** Создаёт золотые (`kind = 0`) или красные (`kind = 1`) частицы, летящие из мира прямо в HUD. */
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
    const energyTarget = readHudTarget("hud-energy", canvasRect, 80, 26);
    const essenceTarget = readHudTarget("hud-essence", canvasRect, 185, 26);

    for (const b of bursts) {
      const startX = offsetX + b.x * zoom;
      const startY = offsetY + b.y * zoom;
      const [endX, endY] = b.kind === 1 ? essenceTarget : energyTarget;
      const count = Math.max(3, Math.min(9, Math.round(b.amount / 18)));
      for (let i = 0; i < count; i += 1) {
        if (this.hudParticles.length >= 160) {
          this.hudParticles.shift();
        }
        const spreadAngle = (Math.PI * 2 * i) / count + (Math.random() - 0.5) * 0.5;
        const spreadDist = 36 + Math.random() * 58;
        this.hudParticles.push({
          startX,
          startY,
          ctrlX: startX + Math.cos(spreadAngle) * spreadDist,
          ctrlY: startY + Math.sin(spreadAngle) * spreadDist,
          endX,
          endY,
          kind: b.kind,
          age: 0,
          duration: 0.52 + Math.random() * 0.24,
          size: 3.0 + Math.random() * 2.2,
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
    for (let i = this.tracers.length - 1; i >= 0; i -= 1) {
      this.tracers[i].ttl -= dtSec;
      if (this.tracers[i].ttl <= 0) {
        this.tracers.splice(i, 1);
      }
    }
    for (let i = this.sparks.length - 1; i >= 0; i -= 1) {
      this.sparks[i].ttl -= dtSec;
      if (this.sparks[i].ttl <= 0) {
        this.sparks.splice(i, 1);
      }
    }
    for (let i = this.hudParticles.length - 1; i >= 0; i -= 1) {
      this.hudParticles[i].age += dtSec;
      if (this.hudParticles[i].age >= this.hudParticles[i].duration) {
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
    visionCircles: ReadonlyArray<number>,
  ): void {
    // 1. Купола щитов с тёмным треком и убывающей дугой времени (`-π/2`).
    for (const s of shields) {
      const color = s.is_mine ? (s.is_upgrade ? 0xe8c584 : 0xa8c7fa) : 0xf28b82;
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
        drawDashedSegment(g, tp.from_x, tp.from_y, tp.to_x, tp.to_y, 10, 8, 2, color, 0.65);
        drawDashedCircle(g, tp.to_x, tp.to_y, ringR, 12, 8, 2.4, color, 0.9);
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
      } else if (t.weaponType === 1) {
        g.circle(t.toX, t.toY, 28 * (1 - alpha * 0.55)).stroke({
          width: 2,
          color: 0x38bdf8,
          alpha: alpha * 0.85,
        });
      }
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

  /** Рисует экранные частицы наград поверх тумана войны на пути к счётчикам HUD. */
  drawHudParticles(g: Graphics): void {
    g.clear();
    for (const p of this.hudParticles) {
      const rawT = Math.min(1, p.age / p.duration);
      // Плавное ускорение к цели (ease-in-out cubic).
      const t = rawT < 0.5 ? 4 * rawT * rawT * rawT : 1 - Math.pow(-2 * rawT + 2, 3) / 2;
      const inv = 1 - t;
      const x = inv * inv * p.startX + 2 * inv * t * p.ctrlX + t * t * p.endX;
      const y = inv * inv * p.startY + 2 * inv * t * p.ctrlY + t * t * p.endY;

      const isEssence = p.kind === 1;
      const glowColor = isEssence ? 0xef4444 : 0xf59e0b;
      const coreColor = isEssence ? 0xfecaca : 0xfef3c7;
      const alpha = rawT > 0.82 ? (1 - rawT) / 0.18 : 1;
      const s = p.size * (1 - rawT * 0.25);

      g.circle(x, y, s * 2.1).fill({ color: glowColor, alpha: alpha * 0.28 });
      // Мини-ромб частицы для драгоценного ощущения.
      g.poly([x, y - s * 1.25, x + s, y, x, y + s * 1.25, x - s, y])
        .fill({ color: coreColor, alpha: alpha * 0.96 });
    }
  }
}

function readHudTarget(
  elementId: string,
  canvasRect: DOMRect,
  fallbackX: number,
  fallbackY: number,
): [number, number] {
  const el = document.getElementById(elementId);
  if (!el) {
    return [fallbackX, fallbackY];
  }
  const rect = el.getBoundingClientRect();
  if (rect.width <= 0 && rect.height <= 0) {
    return [fallbackX, fallbackY];
  }
  return [
    rect.left + rect.width * 0.5 - canvasRect.left,
    rect.top + rect.height * 0.5 - canvasRect.top,
  ];
}
