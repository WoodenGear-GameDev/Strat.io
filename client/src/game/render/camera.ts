import type { ClientGameState, Point2D, VisionCircle } from "../state.ts";

export class CameraController {
  camX = 0;
  camY = 0;
  zoom = 1;
  private minZoom = 0.55;
  private lastFrameMs: number | null = null;
  private camInitialized = false;
  private lastPlayerId: number | null = null;
  private lastOwnZonePos: Point2D | null = null;
  private ownPosScratch: Point2D = { x: 0, y: 0 };
  private camFlyTarget: Point2D | null = null;
  private camFollowPaused = false;
  private lastTrackedSquad = 0;
  private wasTransferring = false;
  private transferFollowActive = false;
  private transferElapsed = 0;
  private transferVelX = 0;
  private transferVelY = 0;
  private droneTargetX: number | null = null;
  private droneTargetY: number | null = null;
  private droneVelX = 0;
  private droneVelY = 0;

  reset(): void {
    this.lastFrameMs = null;
    this.minZoom = 0.55;
    this.zoom = 1;
    this.camInitialized = false;
    this.lastPlayerId = null;
    this.lastOwnZonePos = null;
    this.camFlyTarget = null;
    this.camFollowPaused = false;
    this.lastTrackedSquad = 0;
    this.wasTransferring = false;
    this.transferFollowActive = false;
    this.transferElapsed = 0;
    this.transferVelX = 0;
    this.transferVelY = 0;
    this.droneTargetX = null;
    this.droneTargetY = null;
    this.droneVelX = 0;
    this.droneVelY = 0;
  }

  zoomAt(factor: number): void {
    this.zoom = Math.max(this.minZoom, Math.min(1.85, this.zoom * factor));
  }

  centerOn(wx: number, wy: number): void {
    this.camX = wx;
    this.camY = wy;
    this.camFlyTarget = null;
    this.camFollowPaused = false;
    this.camInitialized = true;
    this.transferFollowActive = false;
    this.transferVelX = 0;
    this.transferVelY = 0;
    this.droneTargetX = null;
    this.droneTargetY = null;
    this.droneVelX = 0;
    this.droneVelY = 0;
  }

  flyTo(wx: number, wy: number): void {
    this.camFlyTarget = { x: wx, y: wy };
    this.camFollowPaused = false;
    this.transferFollowActive = false;
    this.droneTargetX = null;
    this.droneTargetY = null;
  }

  resumeFollow(): void {
    this.camFollowPaused = false;
    this.droneTargetX = null;
    this.droneTargetY = null;
  }

  panBy(screenDx: number, screenDy: number): void {
    this.camFlyTarget = null;
    this.camFollowPaused = true;
    this.transferFollowActive = false;
    this.transferVelX = 0;
    this.transferVelY = 0;
    this.droneTargetX = null;
    this.droneTargetY = null;
    this.droneVelX = 0;
    this.droneVelY = 0;
    this.camX -= screenDx / this.zoom;
    this.camY -= screenDy / this.zoom;
  }

  screenToWorld(sx: number, sy: number, width: number, height: number): { x: number; y: number } {
    return {
      x: (sx - width / 2) / this.zoom + this.camX,
      y: (sy - height / 2) / this.zoom + this.camY,
    };
  }

  update(
    state: ClientGameState,
    alpha: number,
    visionCircles: VisionCircle[],
    now: number,
  ): void {
    const dt =
      this.lastFrameMs === null ? 0.016 : Math.min(0.05, Math.max(0.001, (now - this.lastFrameMs) / 1000));
    this.lastFrameMs = now;

    if (state.playerId !== this.lastPlayerId) {
      this.lastPlayerId = state.playerId;
      this.camInitialized = false;
      this.lastOwnZonePos = null;
      this.camFlyTarget = null;
      this.wasTransferring = false;
      this.transferFollowActive = false;
      this.transferElapsed = 0;
      this.transferVelX = 0;
      this.transferVelY = 0;
      this.droneTargetX = null;
      this.droneTargetY = null;
      this.droneVelX = 0;
      this.droneVelY = 0;
    }

    if (state.playerId === null) return;
    const ownZone = state.zones.get(state.playerId);
    if (!ownZone) return;

    const ownRenderPos = state.getZoneRenderPos(state.playerId, alpha, this.ownPosScratch);
    const ownX = ownRenderPos ? ownRenderPos.x : ownZone.x;
    const ownY = ownRenderPos ? ownRenderPos.y : ownZone.y;
    const transferring = (ownZone.flags & 4) !== 0;

    const prevOwnPos = this.lastOwnZonePos;
    if (!this.camInitialized) {
      this.camX = ownX;
      this.camY = ownY;
      this.camInitialized = true;
    } else if (
      !transferring &&
      prevOwnPos &&
      Math.hypot(ownX - prevOwnPos.x, ownY - prevOwnPos.y) > 420
    ) {
      // Zone teleported — snap/fly camera to new HQ location
      this.camX = ownX;
      this.camY = ownY;
      this.camFlyTarget = null;
      this.transferFollowActive = false;
      this.transferVelX = 0;
      this.transferVelY = 0;
      this.droneTargetX = null;
      this.droneTargetY = null;
      this.droneVelX = 0;
      this.droneVelY = 0;
    } else if (
      prevOwnPos &&
      state.cameraAnchor === "hq" &&
      !this.camFollowPaused &&
      !this.transferFollowActive &&
      this.camFlyTarget === null
    ) {
      // Ride smoothly along with the base whenever Engines (or gravity/repulsion) move it
      const bdx = ownX - prevOwnPos.x;
      const bdy = ownY - prevOwnPos.y;
      if (Math.abs(bdx) > 1e-4 || Math.abs(bdy) > 1e-4) {
        this.camX += bdx;
        this.camY += bdy;
      }
    }
    if (this.lastOwnZonePos) {
      this.lastOwnZonePos.x = ownX;
      this.lastOwnZonePos.y = ownY;
    } else {
      this.lastOwnZonePos = { x: ownX, y: ownY };
    }

    if (transferring && !this.wasTransferring) {
      if (state.cameraAnchor === "hq" || Math.hypot(ownX - this.camX, ownY - this.camY) < 1400) {
        this.transferFollowActive = true;
        this.transferElapsed = 0;
        this.transferVelX = 0;
        this.transferVelY = 0;
        this.camFollowPaused = false;
        this.camFlyTarget = null;
      }
    }
    this.wasTransferring = transferring;

    this.minZoom = 0.55;
    if (this.zoom < this.minZoom) {
      this.zoom = this.minZoom;
    }

    if (state.activeSquad !== this.lastTrackedSquad) {
      this.lastTrackedSquad = state.activeSquad;
      this.droneTargetX = null;
      this.droneTargetY = null;
      this.droneVelX = 0;
      this.droneVelY = 0;
      if (state.activeSquad > 0) {
        this.camFollowPaused = false;
        this.camFlyTarget = null;
        this.transferFollowActive = false;
      }
    }

    const followingDrones = !this.camFollowPaused && state.cameraAnchor === "drones";

    if (this.transferFollowActive) {
      if (transferring) {
        this.transferElapsed += dt;
      }
      // Smooth ease-in-out spring: base visibly surges ahead at start, then camera accelerates and catches up smoothly
      const u = Math.min(1, this.transferElapsed / 1.1);
      const ease = u * u * (3 - 2 * u);
      const omega = transferring ? 3.2 + 4.3 * ease : 8.5;
      const x = omega * dt;
      const exp = 1 / (1 + x + 0.48 * x * x + 0.235 * x * x * x);
      const changeX = this.camX - ownX;
      const changeY = this.camY - ownY;
      const tempX = (this.transferVelX + omega * changeX) * dt;
      const tempY = (this.transferVelY + omega * changeY) * dt;
      this.transferVelX = (this.transferVelX - omega * tempX) * exp;
      this.transferVelY = (this.transferVelY - omega * tempY) * exp;
      this.camX = ownX + (changeX + tempX) * exp;
      this.camY = ownY + (changeY + tempY) * exp;

      if (
        !transferring &&
        Math.hypot(ownX - this.camX, ownY - this.camY) < 3 &&
        Math.hypot(this.transferVelX, this.transferVelY) < 15
      ) {
        this.camX = ownX;
        this.camY = ownY;
        this.transferVelX = 0;
        this.transferVelY = 0;
        this.transferFollowActive = false;
      }
    } else if (followingDrones) {
      this.camFlyTarget = null;
      const droneFocus = state.getDroneFocusTarget(alpha);
      if (droneFocus) {
        // Stage 1: Deadzone-buffered low-pass target absorbs combat/orbit wobble without lag
        const deadzone = 22;
        if (this.droneTargetX === null || this.droneTargetY === null) {
          this.droneTargetX = droneFocus.x;
          this.droneTargetY = droneFocus.y;
        } else {
          const tdx = droneFocus.x - this.droneTargetX;
          const tdy = droneFocus.y - this.droneTargetY;
          const td = Math.hypot(tdx, tdy);
          if (td > 2200) {
            this.droneTargetX = droneFocus.x;
            this.droneTargetY = droneFocus.y;
          } else if (td > deadzone) {
            const goalX = droneFocus.x - (tdx / td) * deadzone;
            const goalY = droneFocus.y - (tdy / td) * deadzone;
            const targetRate = 1 - Math.exp(-8 * dt);
            this.droneTargetX += (goalX - this.droneTargetX) * targetRate;
            this.droneTargetY += (goalY - this.droneTargetY) * targetRate;
          }
        }

        // Stage 2: Critically damped spring prevents abrupt snaps & side-to-side jitter
        const dx = this.droneTargetX - this.camX;
        const dy = this.droneTargetY - this.camY;
        const d = Math.hypot(dx, dy);
        if (d > 2200) {
          this.camX = this.droneTargetX;
          this.camY = this.droneTargetY;
          this.droneVelX = 0;
          this.droneVelY = 0;
        } else {
          const farT = Math.min(1, d / 500);
          const omega = 5.5 + 4.0 * farT;
          const x = omega * dt;
          const exp = 1 / (1 + x + 0.48 * x * x + 0.235 * x * x * x);
          const changeX = this.camX - this.droneTargetX;
          const changeY = this.camY - this.droneTargetY;
          const tempX = (this.droneVelX + omega * changeX) * dt;
          const tempY = (this.droneVelY + omega * changeY) * dt;
          this.droneVelX = (this.droneVelX - omega * tempX) * exp;
          this.droneVelY = (this.droneVelY - omega * tempY) * exp;
          this.camX = this.droneTargetX + (changeX + tempX) * exp;
          this.camY = this.droneTargetY + (changeY + tempY) * exp;
        }
      }
    } else if (this.camFlyTarget) {
      this.droneTargetX = null;
      this.droneTargetY = null;
      this.droneVelX = 0;
      this.droneVelY = 0;
      const dx = this.camFlyTarget.x - this.camX;
      const dy = this.camFlyTarget.y - this.camY;
      const d = Math.hypot(dx, dy);
      if (d <= 6 || d > 2200) {
        this.camX = this.camFlyTarget.x;
        this.camY = this.camFlyTarget.y;
        this.camFlyTarget = null;
      } else {
        const followRate = 1 - Math.exp(-14 * dt);
        this.camX += dx * followRate;
        this.camY += dy * followRate;
      }
    } else {
      this.droneTargetX = null;
      this.droneTargetY = null;
      this.droneVelX = 0;
      this.droneVelY = 0;
    }

    // Clamp camera smoothly inside active vision circles ONLY when not auto-tracking/flying to owned focus
    // (preventing vision-circle ping-pong when a squad spreads >580px or during cross-fog camera transitions).
    const holdingDroneFreeze =
      state.cameraAnchor === "drones" &&
      state.activeSquad > 0 &&
      (state.reinforceSquad === state.activeSquad ||
        state.droneFreezeHold?.squad === state.activeSquad);
    const allowVisionClamp =
      !holdingDroneFreeze &&
      !followingDrones &&
      !this.transferFollowActive &&
      this.camFlyTarget === null;
    if (allowVisionClamp && visionCircles.length > 0) {
      let inside = false;
      let bestDist = Infinity;
      let projX = ownX;
      let projY = ownY;
      for (const c of visionCircles) {
        const dx = this.camX - c.x;
        const dy = this.camY - c.y;
        const d = Math.hypot(dx, dy);
        if (d <= c.r) {
          inside = true;
          break;
        }
        const excess = d - c.r;
        if (excess < bestDist) {
          bestDist = excess;
          projX = c.x + (dx / d) * c.r;
          projY = c.y + (dy / d) * c.r;
        }
      }
      if (!inside) {
        const pull = bestDist > 600 ? 1 : 1 - Math.exp(-16 * dt);
        this.camX += (projX - this.camX) * pull;
        this.camY += (projY - this.camY) * pull;
      }
    }
  }
}
