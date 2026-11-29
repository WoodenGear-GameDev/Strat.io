import { CameraController } from "./render/camera.ts";
import {
  drawAttractorsOverFog,
  drawBuildings,
  drawEffects,
  drawEssenceOrbs,
  drawHpBars,
  drawProjectiles,
  drawUnits,
} from "./render/entities.ts";
import { drawMinimap, hitTestMinimap } from "./render/minimap.ts";
import { drawBuildingHighlights, drawOverlays } from "./render/overlays.ts";
import type { ZonePosition } from "./render/primitives.ts";
import {
  drawArenaBorder,
  drawCoreAndRings,
  drawGrid,
  drawOwnHexGrid,
  drawVisionFog,
  drawZones,
} from "./render/worldLayers.ts";
import type { ClientGameState } from "./state.ts";

export class CanvasRenderer {
  private ctx: CanvasRenderingContext2D;
  private fogCanvas: HTMLCanvasElement;
  private fogCtx: CanvasRenderingContext2D;
  private width = 0;
  private height = 0;
  private camera = new CameraController();
  private unitAngles = new Map<number, number>();
  private zonePositionsBuf = new Map<number, ZonePosition>();
  private zonePosScratch = { x: 0, y: 0 };

  get camX(): number {
    return this.camera.camX;
  }

  set camX(v: number) {
    this.camera.camX = v;
  }

  get camY(): number {
    return this.camera.camY;
  }

  set camY(v: number) {
    this.camera.camY = v;
  }

  get zoom(): number {
    return this.camera.zoom;
  }

  set zoom(v: number) {
    this.camera.zoom = v;
  }

  constructor(private canvas: HTMLCanvasElement) {
    const ctx = canvas.getContext("2d", { alpha: false });
    if (!ctx) {
      throw new Error("Canvas2D context is not available");
    }
    this.ctx = ctx;
    this.fogCanvas = document.createElement("canvas");
    const fctx = this.fogCanvas.getContext("2d");
    if (!fctx) {
      throw new Error("Fog Canvas2D context is not available");
    }
    this.fogCtx = fctx;
    this.resize();
  }

  resize(): void {
    const dpr = window.devicePixelRatio || 1;
    this.width = window.innerWidth;
    this.height = window.innerHeight;
    this.canvas.width = Math.floor(this.width * dpr);
    this.canvas.height = Math.floor(this.height * dpr);
    this.fogCanvas.width = Math.max(1, this.width);
    this.fogCanvas.height = Math.max(1, this.height);
    this.ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  }

  resetCamera(): void {
    this.camera.reset();
  }

  zoomAt(factor: number, _screenX: number, _screenY: number): void {
    this.camera.zoomAt(factor);
  }

  centerOn(wx: number, wy: number): void {
    this.camera.centerOn(wx, wy);
  }

  flyTo(wx: number, wy: number): void {
    this.camera.flyTo(wx, wy);
  }

  resumeFollow(): void {
    this.camera.resumeFollow();
  }

  panBy(screenDx: number, screenDy: number): void {
    this.camera.panBy(screenDx, screenDy);
  }

  screenToWorld(sx: number, sy: number): { x: number; y: number } {
    return this.camera.screenToWorld(sx, sy, this.width, this.height);
  }

  hitTestMinimap(sx: number, sy: number, mapRadius: number): { x: number; y: number } | null {
    return hitTestMinimap(sx, sy, this.width, this.height, mapRadius);
  }

  getZonePosition(playerId: number): ZonePosition | undefined {
    return this.zonePositionsBuf.get(playerId);
  }

  render(state: ClientGameState, now: number): void {
    const ctx = this.ctx;
    ctx.fillStyle = "#121316";
    ctx.fillRect(0, 0, this.width, this.height);

    const elapsedMs = Math.max(0, now - state.snapshotTime);
    const intervalMs = Math.max(1, state.tickIntervalMs);
    const alpha = Math.max(0, Math.min(1, elapsedMs / intervalMs));
    state.snapElapsedSec = Math.min(0.6, elapsedMs / 1000);
    state.snapExtraSec = elapsedMs > intervalMs ? (elapsedMs - intervalMs) / 1000 : 0;

    const zonePositions = this.collectZonePositions(state, alpha);
    const visionCircles = state.getVisionCircles(alpha, zonePositions);
    this.camera.update(state, alpha, visionCircles, now);

    ctx.save();
    ctx.translate(this.width / 2, this.height / 2);
    ctx.scale(this.camera.zoom, this.camera.zoom);
    ctx.translate(-this.camera.camX, -this.camera.camY);

    drawGrid(
      ctx,
      this.camera.camX,
      this.camera.camY,
      this.camera.zoom,
      this.width,
      this.height,
      state.mapRadius,
    );
    drawArenaBorder(ctx, state.mapRadius);
    drawCoreAndRings(ctx, state);
    drawZones(ctx, state, zonePositions, visionCircles, now);
    drawOwnHexGrid(ctx, state, zonePositions);
    drawOverlays(ctx, state, zonePositions, visionCircles, alpha);
    drawBuildings(ctx, state, zonePositions, now, visionCircles);
    drawEssenceOrbs(ctx, state, alpha, visionCircles, now);
    drawUnits(ctx, state, alpha, visionCircles, this.unitAngles, now);
    drawProjectiles(ctx, state, alpha, visionCircles);
    drawHpBars(ctx, state, zonePositions, alpha, visionCircles);
    drawEffects(ctx, state);
    drawBuildingHighlights(ctx, state, zonePositions, now);

    ctx.restore();

    if (state.playerId !== null) {
      drawVisionFog(
        ctx,
        this.fogCtx,
        this.fogCanvas,
        this.width,
        this.height,
        this.camera.camX,
        this.camera.camY,
        this.camera.zoom,
        state,
        visionCircles,
      );
      drawAttractorsOverFog(
        ctx,
        state,
        this.camera.camX,
        this.camera.camY,
        this.camera.zoom,
        this.width,
        this.height,
        now,
      );
      this.drawBaseDamageVignette(ctx, state, now);
      drawMinimap(
        ctx,
        this.width,
        this.height,
        this.camera.camX,
        this.camera.camY,
        state,
        zonePositions,
        visionCircles,
        now,
      );
    }
  }

  private drawBaseDamageVignette(
    ctx: CanvasRenderingContext2D,
    state: ClientGameState,
    now: number,
  ): void {
    const elapsed = now - state.lastBaseDamagedAtMs;
    const durationMs = 1350;
    if (elapsed < 0 || elapsed >= durationMs) return;

    const t = 1 - elapsed / durationMs;
    const pulse = 0.84 + 0.16 * Math.sin(now * 0.02);
    const edgeAlpha = 0.42 * t * t * pulse;
    const midAlpha = 0.14 * t * t * pulse;

    const cx = this.width * 0.5;
    const cy = this.height * 0.5;
    const innerR = Math.min(this.width, this.height) * 0.30;
    const outerR = Math.hypot(cx, cy) * 1.06;

    ctx.save();
    const grad = ctx.createRadialGradient(cx, cy, innerR, cx, cy, outerR);
    grad.addColorStop(0, "rgba(220, 38, 38, 0)");
    grad.addColorStop(0.62, `rgba(220, 38, 38, ${midAlpha.toFixed(3)})`);
    grad.addColorStop(1, `rgba(185, 28, 28, ${edgeAlpha.toFixed(3)})`);
    ctx.fillStyle = grad;
    ctx.fillRect(0, 0, this.width, this.height);
    ctx.restore();
  }

  private collectZonePositions(
    state: ClientGameState,
    alpha: number,
  ): Map<number, ZonePosition> {
    const positions = this.zonePositionsBuf;
    for (const pid of positions.keys()) {
      if (!state.zones.has(pid)) {
        positions.delete(pid);
      }
    }
    for (const z of state.zones.values()) {
      const pos = state.getZoneRenderPos(z.playerId, alpha, this.zonePosScratch);
      const x = pos ? pos.x : z.x;
      const y = pos ? pos.y : z.y;
      const existing = positions.get(z.playerId);
      if (existing) {
        existing.x = x;
        existing.y = y;
        existing.radius = z.radius;
      } else {
        positions.set(z.playerId, { x, y, radius: z.radius });
      }
    }
    return positions;
  }
}
