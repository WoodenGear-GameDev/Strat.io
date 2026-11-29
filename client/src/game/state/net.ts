import type { Point2D } from "../hex.ts";

interface MotionTrack {
  prevX: number;
  prevY: number;
  currX: number;
  currY: number;
  vx: number;
  vy: number;
  errX: number;
  errY: number;
  lastX: number;
  lastY: number;
  seenGen: number;
}

const MAX_EXTRAPOLATION_SEC = 0.35;
const EXTRAP_DAMP_K = 3.8;
const ERROR_DECAY_RATE = 14.0;
const TELEPORT_SNAP_DIST = 260;

/**
 * Jitter & packet-loss motion compensator:
 * - Linearly interpolates between authoritative snapshots during normal intervals.
 * - Smoothly extrapolates along estimated velocity with exponential damping up to 350ms when packets drop.
 * - Absorbs post-loss corrections via exponentially decaying visual error offsets so nothing snaps or freezes.
 */
export class EntityMotionTracker {
  private tracks = new Map<number, MotionTrack>();
  private gen = 0;

  clear(): void {
    this.tracks.clear();
    this.gen = 0;
  }

  beginSnapshot(): void {
    this.gen += 1;
  }

  push(id: number, x: number, y: number, serverDtSec: number, maxSpeedPxPerSec = 1400): void {
    const existing = this.tracks.get(id);
    if (!existing) {
      this.tracks.set(id, {
        prevX: x,
        prevY: y,
        currX: x,
        currY: y,
        vx: 0,
        vy: 0,
        errX: 0,
        errY: 0,
        lastX: x,
        lastY: y,
        seenGen: this.gen,
      });
      return;
    }

    const dx = x - existing.currX;
    const dy = y - existing.currY;
    const jump = Math.hypot(dx, dy);

    if (jump > TELEPORT_SNAP_DIST) {
      // Teleport or respawn jump — snap immediately with zero ghost error
      existing.prevX = x;
      existing.prevY = y;
      existing.currX = x;
      existing.currY = y;
      existing.vx = 0;
      existing.vy = 0;
      existing.errX = 0;
      existing.errY = 0;
      existing.lastX = x;
      existing.lastY = y;
      existing.seenGen = this.gen;
      return;
    }

    // Carry over visual continuity from where the entity was last rendered on screen
    const newErrX = existing.lastX - existing.currX;
    const newErrY = existing.lastY - existing.currY;
    const errMag = Math.hypot(newErrX, newErrY);
    if (errMag < 200) {
      existing.errX = newErrX;
      existing.errY = newErrY;
    } else {
      existing.errX = 0;
      existing.errY = 0;
    }

    existing.prevX = existing.currX;
    existing.prevY = existing.currY;
    existing.currX = x;
    existing.currY = y;

    const dt = Math.max(0.02, Math.min(0.6, serverDtSec));
    let vx = dx / dt;
    let vy = dy / dt;
    const spd = Math.hypot(vx, vy);
    if (spd > maxSpeedPxPerSec && spd > 0.001) {
      const s = maxSpeedPxPerSec / spd;
      vx *= s;
      vy *= s;
    }
    // Mild velocity smoothing to suppress single-tick network jitter
    existing.vx = existing.vx * 0.25 + vx * 0.75;
    existing.vy = existing.vy * 0.25 + vy * 0.75;
    existing.seenGen = this.gen;
  }

  endSnapshot(): void {
    for (const [id, tr] of this.tracks) {
      if (tr.seenGen !== this.gen) {
        this.tracks.delete(id);
      }
    }
  }

  decayErrors(dtSec: number): void {
    if (dtSec <= 0 || this.tracks.size === 0) return;
    const decay = Math.exp(-ERROR_DECAY_RATE * dtSec);
    for (const tr of this.tracks.values()) {
      if (Math.abs(tr.errX) > 0.05 || Math.abs(tr.errY) > 0.05) {
        tr.errX *= decay;
        tr.errY *= decay;
      } else {
        tr.errX = 0;
        tr.errY = 0;
      }
    }
  }

  sample(id: number, alpha: number, extraSec: number, out?: Point2D): Point2D | null {
    const tr = this.tracks.get(id);
    if (!tr) return null;

    let x: number;
    let y: number;
    if (extraSec <= 0) {
      const a = Math.max(0, Math.min(1, alpha));
      x = tr.prevX + (tr.currX - tr.prevX) * a;
      y = tr.prevY + (tr.currY - tr.prevY) * a;
    } else {
      const clampedT = Math.min(MAX_EXTRAPOLATION_SEC, extraSec);
      const dampedT = (1 - Math.exp(-EXTRAP_DAMP_K * clampedT)) / EXTRAP_DAMP_K;
      x = tr.currX + tr.vx * dampedT;
      y = tr.currY + tr.vy * dampedT;
    }

    x += tr.errX;
    y += tr.errY;
    tr.lastX = x;
    tr.lastY = y;

    if (out) {
      out.x = x;
      out.y = y;
      return out;
    }
    return { x, y };
  }

  prevPos(id: number): Point2D | null {
    const tr = this.tracks.get(id);
    return tr ? { x: tr.prevX, y: tr.prevY } : null;
  }

  prevStep(id: number): { dx: number; dy: number } | null {
    const tr = this.tracks.get(id);
    return tr ? { dx: tr.currX - tr.prevX, dy: tr.currY - tr.prevY } : null;
  }
}
