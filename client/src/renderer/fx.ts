/**
 * Боевые и тактические эффекты PixiJS v8 (`fx.ts`):
 * - трассеры `hitscan` (3 режима Турели + Стрелок) и вспышка сплеша Плазмы;
 * - короткий клиентский рывок при `MeleeHit`;
 * - купола щитов базы и индикатор прицела/зарядки Гиперпрыжка.
 */
import type { Graphics } from "pixi.js";
import type { HitscanShotView, MeleeHitView, ShieldView, TeleportView } from "./types";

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

const WEAPON_COLORS: ReadonlyArray<{ color: number; width: number }> = [
  { color: 0x38bdf8, width: 2 }, // 0: Автопушка
  { color: 0xf59e0b, width: 3.5 }, // 1: Плазма
  { color: 0xe879f9, width: 4.5 }, // 2: Осадная
  { color: 0xe2e8f0, width: 1.5 }, // 3: Стрелок
];

export class FxState {
  private readonly tracers: Tracer[] = [];
  private readonly meleePulses = new Map<number, MeleePulse>();

  pushHitscanShots(shots: ReadonlyArray<HitscanShotView>): void {
    for (const s of shots) {
      const maxTtl = s.weapon_type === 2 ? 0.22 : 0.13;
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

  pushMeleeHits(hits: ReadonlyArray<MeleeHitView>): void {
    for (const h of hits) {
      const angle = (h.dir_u8 / 256) * Math.PI * 2;
      this.meleePulses.set(h.drone_id, {
        dx: Math.cos(angle) * 7,
        dy: Math.sin(angle) * 7,
        ttl: 0.11,
        maxTtl: 0.11,
      });
    }
  }

  step(dtSec: number): Map<number, [number, number]> {
    for (let i = this.tracers.length - 1; i >= 0; i -= 1) {
      this.tracers[i].ttl -= dtSec;
      if (this.tracers[i].ttl <= 0) {
        this.tracers.splice(i, 1);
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
    graphics: Graphics,
    shields: ReadonlyArray<ShieldView>,
    tp: TeleportView | null | undefined,
  ): void {
    graphics.clear();

    for (const s of shields) {
      const color = s.is_mine ? 0x38bdf8 : 0xf87171;
      graphics
        .circle(s.x, s.y, s.radius)
        .fill({ color, alpha: 0.08 })
        .stroke({ width: 3, color, alpha: 0.7 });
    }

    if (tp) {
      const color = tp.valid ? 0xa855f7 : 0xef4444;
      graphics
        .moveTo(tp.from_x, tp.from_y)
        .lineTo(tp.to_x, tp.to_y)
        .stroke({ width: 2, color, alpha: 0.6 })
        .circle(tp.to_x, tp.to_y, 36)
        .stroke({ width: 2.5, color, alpha: 0.85 });

      if (tp.progress > 0.01) {
        graphics
          .circle(tp.from_x, tp.from_y, 45 * (1 - tp.progress * 0.6))
          .stroke({ width: 3, color: 0xc084fc, alpha: 0.9 })
          .circle(tp.to_x, tp.to_y, 36 * tp.progress)
          .fill({ color: 0xa855f7, alpha: 0.28 });
      }
    }

    for (const t of this.tracers) {
      const alpha = Math.max(0, t.ttl / t.maxTtl);
      const style = WEAPON_COLORS[t.weaponType] ?? WEAPON_COLORS[0];
      graphics
        .moveTo(t.fromX, t.fromY)
        .lineTo(t.toX, t.toY)
        .stroke({ width: style.width, color: style.color, alpha });

      if (t.weaponType === 1) {
        graphics
          .circle(t.toX, t.toY, 28 * (1 - alpha * 0.5))
          .stroke({ width: 2, color: style.color, alpha: alpha * 0.8 });
      }
    }
  }
}
