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
  predActive: boolean;
  predX: number;
  predY: number;
  predVx: number;
  predVy: number;
  predUntilSeq: number;
  predStartedMs: number;
  seenGen: number;
}

const MAX_EXTRAPOLATION_SEC = 0.35;
const EXTRAP_DAMP_K = 4.2;
const TELEPORT_SNAP_DIST = 260;
const PRED_TIMEOUT_MS = 1600;
const MAX_ERR_BLEND_DIST = 260;
const LAT_DECAY_RATE = 11.0;
const CATCHUP_DECAY_RATE = 12.5;
const FORWARD_LEAD_DECAY_RATE = 5.5;
const IDLE_DECAY_RATE = 11.0;
const PRED_ERR_DECAY_RATE = 12.0;

/** Modular u16 check: returns true once `ackSeq` has reached or passed `targetSeq`. */
export function isSeqAcked(ackSeq: number, targetSeq: number): boolean {
  return ((ackSeq - targetSeq) & 0xffff) < 0x8000;
}

/**
 * Low-latency jitter, packet-loss, and client-prediction motion compensator:
 * - Pure, side-effect-free `sample()` so vision/hit-test queries at alpha=1 never corrupt continuity.
 * - Multi-tick drop recovery splits the incoming jump by `tickDelta` (`segPrev = curr - dx/tickDelta`)
 *   so post-loss catch-up never overshoots or surges.
 * - Supports per-entity optimistic client prediction (`predActive`) anchored from the current rendered
 *   screen position until the server confirms `ackCmdSeq >= predUntilSeq`, then reconciles discrepancies
 *   directionally (no backward rubberband when predicted motion is ahead along the same heading).
 */
export class EntityMotionTracker {
  private tracks = new Map<number, MotionTrack>();
  private gen = 0;
  private lastAlpha = 1;
  private lastExtraSec = 0;

  clear(): void {
    this.tracks.clear();
    this.gen = 0;
    this.lastAlpha = 1;
    this.lastExtraSec = 0;
  }

  /** Called once per render frame with the live frame's interpolation progress. */
  commitFrame(alpha: number, extraSec: number): void {
    this.lastAlpha = Math.max(0, Math.min(1, alpha));
    this.lastExtraSec = Math.max(0, extraSec);
  }

  beginSnapshot(): void {
    this.gen += 1;
  }

  private evalTrack(tr: MotionTrack, alpha: number, extraSec: number): { x: number; y: number } {
    let x: number;
    let y: number;
    if (tr.predActive) {
      x = tr.predX;
      y = tr.predY;
    } else if (extraSec <= 0) {
      const a = Math.max(0, Math.min(1, alpha));
      x = tr.prevX + (tr.currX - tr.prevX) * a;
      y = tr.prevY + (tr.currY - tr.prevY) * a;
    } else {
      const clampedT = Math.min(MAX_EXTRAPOLATION_SEC, extraSec);
      const dampedT = (1 - Math.exp(-EXTRAP_DAMP_K * clampedT)) / EXTRAP_DAMP_K;
      x = tr.currX + tr.vx * dampedT;
      y = tr.currY + tr.vy * dampedT;
    }
    return { x: x + tr.errX, y: y + tr.errY };
  }

  push(
    id: number,
    x: number,
    y: number,
    serverDtSec: number,
    tickDelta = 1,
    maxSpeedPxPerSec = 1400,
    ackCmdSeq = 0,
    nowMs = 0,
  ): void {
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
        predActive: false,
        predX: x,
        predY: y,
        predVx: 0,
        predVy: 0,
        predUntilSeq: 0,
        predStartedMs: 0,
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
      existing.predActive = false;
      existing.predX = x;
      existing.predY = y;
      existing.predVx = 0;
      existing.predVy = 0;
      existing.seenGen = this.gen;
      return;
    }

    const dt = Math.max(0.02, Math.min(0.6, serverDtSec));
    let vx = dx / dt;
    let vy = dy / dt;
    const spd = Math.hypot(vx, vy);
    if (spd > maxSpeedPxPerSec && spd > 0.001) {
      const s = maxSpeedPxPerSec / spd;
      vx *= s;
      vy *= s;
    }
    const velBlend = tickDelta > 2 ? 0.85 : 0.75;
    existing.vx = existing.vx * (1 - velBlend) + vx * velBlend;
    existing.vy = existing.vy * (1 - velBlend) + vy * velBlend;

    // Split multi-tick drops so the interpolation segment spans exactly 1 nominal tick (no speed surge / overshoot)
    const steps = Math.max(1, tickDelta);
    const segPrevX = x - dx / steps;
    const segPrevY = y - dy / steps;

    if (existing.predActive) {
      const acked =
        isSeqAcked(ackCmdSeq, existing.predUntilSeq) ||
        (nowMs > 0 && nowMs - existing.predStartedMs > PRED_TIMEOUT_MS);

      existing.prevX = segPrevX;
      existing.prevY = segPrevY;
      existing.currX = x;
      existing.currY = y;
      existing.seenGen = this.gen;

      if (!acked) {
        // Server has not yet processed our click — keep predicted motion undisturbed,
        // applying only a generous safety tether so extreme packet loss can't drift infinitely.
        const tetherDx = existing.predX - x;
        const tetherDy = existing.predY - y;
        const tetherDist = Math.hypot(tetherDx, tetherDy);
        if (tetherDist > 220 && tetherDist > 0.001) {
          const s = 220 / tetherDist;
          existing.predX = x + tetherDx * s;
          existing.predY = y + tetherDy * s;
        }
        return;
      }

      // Server confirmed our command! Hand off smoothly from predicted visual pos to authoritative track.
      const visX = existing.predX + existing.errX;
      const visY = existing.predY + existing.errY;
      existing.predActive = false;
      const newErrX = visX - segPrevX;
      const newErrY = visY - segPrevY;
      if (Math.hypot(newErrX, newErrY) < MAX_ERR_BLEND_DIST) {
        existing.errX = newErrX;
        existing.errY = newErrY;
      } else {
        existing.errX = 0;
        existing.errY = 0;
      }
      return;
    }

    // Standard authoritative update: preserve exact visual continuity from last rendered frame
    const vis = this.evalTrack(existing, this.lastAlpha, this.lastExtraSec);
    const newErrX = vis.x - segPrevX;
    const newErrY = vis.y - segPrevY;
    if (Math.hypot(newErrX, newErrY) < MAX_ERR_BLEND_DIST) {
      existing.errX = newErrX;
      existing.errY = newErrY;
    } else {
      existing.errX = 0;
      existing.errY = 0;
    }

    existing.prevX = segPrevX;
    existing.prevY = segPrevY;
    existing.currX = x;
    existing.currY = y;
    existing.seenGen = this.gen;
  }

  endSnapshot(): void {
    for (const [id, tr] of this.tracks) {
      if (tr.seenGen !== this.gen) {
        this.tracks.delete(id);
      }
    }
  }

  /** Anchors optimistic prediction at the entity's exact current rendered position (zero visual pop). */
  startPrediction(
    id: number,
    untilSeq: number,
    nowMs: number,
    initVx = 0,
    initVy = 0,
  ): boolean {
    const tr = this.tracks.get(id);
    if (!tr) return false;
    const vis = this.evalTrack(tr, this.lastAlpha, this.lastExtraSec);
    tr.predActive = true;
    tr.predX = vis.x;
    tr.predY = vis.y;
    tr.predVx = initVx;
    tr.predVy = initVy;
    tr.errX = 0;
    tr.errY = 0;
    tr.predUntilSeq = untilSeq;
    tr.predStartedMs = nowMs;
    return true;
  }

  isPredicting(id: number): boolean {
    return this.tracks.get(id)?.predActive === true;
  }

  getPredictedPos(id: number, out?: Point2D): Point2D | null {
    const tr = this.tracks.get(id);
    if (!tr || !tr.predActive) return null;
    if (out) {
      out.x = tr.predX;
      out.y = tr.predY;
      return out;
    }
    return { x: tr.predX, y: tr.predY };
  }

  stepPrediction(
    id: number,
    vx: number,
    vy: number,
    dtSec: number,
    maxLeadFromAuthPx = 140,
  ): { dx: number; dy: number } | null {
    const tr = this.tracks.get(id);
    if (!tr || !tr.predActive || dtSec <= 0) return null;
    const oldX = tr.predX;
    const oldY = tr.predY;
    tr.predVx = vx;
    tr.predVy = vy;
    let nx = oldX + vx * dtSec;
    let ny = oldY + vy * dtSec;
    const leadDx = nx - tr.currX;
    const leadDy = ny - tr.currY;
    const leadDist = Math.hypot(leadDx, leadDy);
    if (leadDist > maxLeadFromAuthPx && leadDist > 0.001) {
      const s = maxLeadFromAuthPx / leadDist;
      nx = tr.currX + leadDx * s;
      ny = tr.currY + leadDy * s;
    }
    tr.predX = nx;
    tr.predY = ny;
    return { dx: nx - oldX, dy: ny - oldY };
  }

  /** Shifts a non-predicting track's visual/authoritative offset smoothly (e.g. patrol drones carried by predicted base). */
  shiftVisualOffset(id: number, dx: number, dy: number): void {
    const tr = this.tracks.get(id);
    if (!tr) return;
    if (tr.predActive) {
      tr.predX += dx;
      tr.predY += dy;
    } else {
      const nx = tr.errX + dx;
      const ny = tr.errY + dy;
      if (Math.hypot(nx, ny) < MAX_ERR_BLEND_DIST) {
        tr.errX = nx;
        tr.errY = ny;
      }
    }
  }

  cancelPrediction(id: number): void {
    const tr = this.tracks.get(id);
    if (!tr || !tr.predActive) return;
    const visX = tr.predX + tr.errX;
    const visY = tr.predY + tr.errY;
    tr.predActive = false;
    const base = this.evalTrack(tr, this.lastAlpha, this.lastExtraSec);
    const errX = visX - (base.x - tr.errX);
    const errY = visY - (base.y - tr.errY);
    if (Math.hypot(errX, errY) < MAX_ERR_BLEND_DIST) {
      tr.errX = errX;
      tr.errY = errY;
    } else {
      tr.errX = 0;
      tr.errY = 0;
    }
  }

  decayErrors(dtSec: number): void {
    if (dtSec <= 0 || this.tracks.size === 0) return;
    const latDecay = Math.exp(-LAT_DECAY_RATE * dtSec);
    const catchupDecay = Math.exp(-CATCHUP_DECAY_RATE * dtSec);
    const idleDecay = Math.exp(-IDLE_DECAY_RATE * dtSec);
    const predDecay = Math.exp(-PRED_ERR_DECAY_RATE * dtSec);

    for (const tr of this.tracks.values()) {
      if (Math.abs(tr.errX) <= 0.05 && Math.abs(tr.errY) <= 0.05) {
        tr.errX = 0;
        tr.errY = 0;
        continue;
      }
      if (tr.predActive) {
        tr.errX *= predDecay;
        tr.errY *= predDecay;
        continue;
      }

      const spd = Math.hypot(tr.vx, tr.vy);
      if (spd > 15) {
        const ux = tr.vx / spd;
        const uy = tr.vy / spd;
        const along = tr.errX * ux + tr.errY * uy;
        const latX = (tr.errX - along * ux) * latDecay;
        const latY = (tr.errY - along * uy) * latDecay;

        let newAlong: number;
        if (along > 0 && along < 120) {
          // Predicted visual is ahead of authoritative stream along the same direction:
          // cap decay speed below server speed so the unit NEVER slides backwards!
          const desiredDrop = along * (1 - Math.exp(-FORWARD_LEAD_DECAY_RATE * dtSec));
          const maxDrop = spd * 0.65 * dtSec;
          newAlong = Math.max(0, along - Math.min(desiredDrop, maxDrop));
        } else {
          newAlong = along * catchupDecay;
        }
        tr.errX = newAlong * ux + latX;
        tr.errY = newAlong * uy + latY;
      } else {
        tr.errX *= idleDecay;
        tr.errY *= idleDecay;
      }
    }
  }

  sample(id: number, alpha: number, extraSec: number, out?: Point2D): Point2D | null {
    const tr = this.tracks.get(id);
    if (!tr) return null;
    const pos = this.evalTrack(tr, alpha, extraSec);
    if (out) {
      out.x = pos.x;
      out.y = pos.y;
      return out;
    }
    return pos;
  }

  /** Returns the current live heading vector (predicted velocity while predicting, else authoritative velocity). */
  heading(id: number): { dx: number; dy: number } | null {
    const tr = this.tracks.get(id);
    if (!tr) return null;
    if (tr.predActive) {
      if (tr.predVx * tr.predVx + tr.predVy * tr.predVy > 25) {
        return { dx: tr.predVx, dy: tr.predVy };
      }
    }
    if (tr.vx * tr.vx + tr.vy * tr.vy > 25) {
      return { dx: tr.vx, dy: tr.vy };
    }
    return { dx: tr.currX - tr.prevX, dy: tr.currY - tr.prevY };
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
