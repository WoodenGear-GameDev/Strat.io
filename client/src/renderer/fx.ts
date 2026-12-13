/**
 * Боевые и тактические эффекты PixiJS v8 (`fx.ts`):
 * - трассеры `hitscan` (3 режима Турели + Стрелок) и вспышка сплеша Плазмы;
 * - короткий клиентский рывок при `MeleeHit` (на 60–120 FPS);
 * - купола щитов базы и индикатор прицела/зарядки Гиперпрыжка (`pendingTp`).
 */
import type { Graphics } from "pixi.js";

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

const ATTRACTOR_RING_COLORS: ReadonlyArray<number> = [0x38bdf8, 0xf59e0b, 0xe879f9];

/** Хранит кратковременные клиентские эффекты между кадрами 60–144 FPS. */
export class FxState {
  private readonly tracers: Tracer[] = [];
  private readonly meleePulses = new Map<number, MeleePulse>();

  /** Добавляет новые `HitscanShot` из WASM (`[from_x, from_y, to_x, to_y, weapon, color, ...]`). */
  pushHitscanShots(flat: Float32Array): void {
    for (let i = 0; i + 5 < flat.length; i += 6) {
      const weaponType = Math.round(flat[i + 4]);
      const maxTtl = weaponType === 2 ? 0.22 : 0.13;
      this.tracers.push({
        fromX: flat[i],
        fromY: flat[i + 1],
        toX: flat[i + 2],
        toY: flat[i + 3],
        weaponType,
        ttl: maxTtl,
        maxTtl,
      });
    }
  }

  /** Добавляет новые `MeleeHit` (`[drone_id, dir_u8, ...]`) для резкого визуального рывка дрона. */
  pushMeleeHits(flat: Float32Array): void {
    for (let i = 0; i + 1 < flat.length; i += 2) {
      const droneId = Math.round(flat[i]);
      const angle = (flat[i + 1] / 256) * Math.PI * 2;
      this.meleePulses.set(droneId, {
        dx: Math.cos(angle) * 7,
        dy: Math.sin(angle) * 7,
        ttl: 0.11,
        maxTtl: 0.11,
      });
    }
  }

  /** Продвигает таймеры эффектов и возвращает текущие визуальные смещения `drone_id -> [dx, dy]`. */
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

  /** Отрисовывает щиты, Аттракторы/телеграфы, превью Гиперпрыжка и трассеры `hitscan`. */
  draw(
    graphics: Graphics,
    shields: Float32Array,
    teleportPreview: Float32Array,
    attractors: Float32Array,
  ): void {
    graphics.clear();

    // 0. Разрушаемые PvE-Аттракторы и их 20-секундные телеграфы (`[x, y, r, hp, tp, ring]`).
    for (let i = 0; i + 5 < attractors.length; i += 6) {
      const ax = attractors[i];
      const ay = attractors[i + 1];
      const r = attractors[i + 2];
      const hpRatio = attractors[i + 3];
      const tpProgress = attractors[i + 4];
      const ring = Math.round(attractors[i + 5]);
      const color = ATTRACTOR_RING_COLORS[ring] ?? ATTRACTOR_RING_COLORS[0];

      if (tpProgress > 0) {
        graphics
          .circle(ax, ay, r * 1.45)
          .stroke({ width: 2.5, color, alpha: 0.75 })
          .circle(ax, ay, Math.max(4, r * tpProgress))
          .fill({ color, alpha: 0.28 })
          .stroke({ width: 2, color: 0xffffff, alpha: 0.65 });
      } else {
        graphics
          .circle(ax, ay, r)
          .fill({ color, alpha: 0.35 })
          .stroke({ width: 3.5, color, alpha: 0.95 })
          .circle(ax, ay, r * 0.48)
          .fill({ color: 0xffffff, alpha: 0.85 });

        const barW = r * 2.1;
        const barY = ay - r - 12;
        graphics
          .rect(ax - barW * 0.5, barY, barW, 5)
          .fill({ color: 0x0f172a, alpha: 0.85 })
          .rect(ax - barW * 0.5, barY, barW * Math.max(0, hpRatio), 5)
          .fill({ color, alpha: 0.95 });
      }
    }

    // 1. Купола активных щитов (`[x, y, shield_r, is_mine, ...]`).
    for (let i = 0; i + 3 < shields.length; i += 4) {
      const color = shields[i + 3] > 0.5 ? 0x38bdf8 : 0xf87171;
      graphics
        .circle(shields[i], shields[i + 1], shields[i + 2])
        .fill({ color, alpha: 0.08 })
        .stroke({ width: 3, color, alpha: 0.7 });
    }

    // 2. Превью / зарядка Гиперпрыжка (`[from_x, from_y, to_x, to_y, progress, valid]`).
    if (teleportPreview.length >= 6) {
      const fx = teleportPreview[0];
      const fy = teleportPreview[1];
      const tx = teleportPreview[2];
      const ty = teleportPreview[3];
      const progress = teleportPreview[4];
      const valid = teleportPreview[5] > 0.5;
      const color = valid ? 0xa855f7 : 0xef4444;

      graphics
        .moveTo(fx, fy)
        .lineTo(tx, ty)
        .stroke({ width: 2, color, alpha: 0.6 })
        .circle(tx, ty, 36)
        .stroke({ width: 2.5, color, alpha: 0.85 });

      if (progress > 0.01) {
        graphics
          .circle(fx, fy, 45 * (1 - progress * 0.6))
          .stroke({ width: 3, color: 0xc084fc, alpha: 0.9 })
          .circle(tx, ty, 36 * progress)
          .fill({ color: 0xa855f7, alpha: 0.28 });
      }
    }

    // 3. Затухающие трассеры `hitscan` и вспышка сплеша Плазмы.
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
