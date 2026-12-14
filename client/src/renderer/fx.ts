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
  DroneView,
  HitscanShotView,
  MeleeHitView,
  ShieldView,
  TeleportView,
} from "../wasm-pkg/stratio_wasm";
import { ATTRACTOR_RING_COLORS_HEX } from "./palette";
import { drawDashedCircle, drawDashedSegment } from "./primitives";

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

      const barW = a.radius * 2.1;
      const barY = a.y - a.radius - 12;
      g.rect(a.x - barW * 0.5, barY, barW, 5)
        .fill({ color: 0x0f172a, alpha: 0.85 })
        .rect(a.x - barW * 0.5, barY, barW * Math.max(0, a.hp_ratio), 5)
        .fill({ color, alpha: 0.95 });
    }
  }
}

export class FxState {
  private readonly tracers: Tracer[] = [];
  private readonly meleePulses = new Map<number, MeleePulse>();
  private readonly sparks: ImpactSpark[] = [];

  /** Очищает все эфемерные частицы и импульсы при разрыве соединения/перезаходе. */
  reset(): void {
    this.tracers.length = 0;
    this.meleePulses.clear();
    this.sparks.length = 0;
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
        const start = -Math.PI / 2;
        g.moveTo(s.x, s.y - s.radius)
          .arc(s.x, s.y, s.radius, start, start + Math.PI * 2 * s.ratio)
          .stroke({ width: 3, color, alpha: 0.88 });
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
        const start = -Math.PI / 2;
        const end = start + Math.PI * 2 * tp.progress;
        g.circle(tp.from_x, tp.from_y, ringR).stroke({ width: 3.5, color: 0x0e1013, alpha: 0.5 });
        g.moveTo(tp.from_x, tp.from_y - ringR)
          .arc(tp.from_x, tp.from_y, ringR, start, end)
          .stroke({ width: 3.2, color: 0xbaa5e0, alpha: 0.92 });
        g.circle(tp.to_x, tp.to_y, ringR)
          .fill({ color: 0xbaa5e0, alpha: 0.14 * tp.progress })
          .stroke({ width: 3.5, color: 0x0e1013, alpha: 0.5 });
        g.moveTo(tp.to_x, tp.to_y - ringR)
          .arc(tp.to_x, tp.to_y, ringR, start, end)
          .stroke({ width: 3.2, color: 0xbaa5e0, alpha: 0.92 });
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
}
