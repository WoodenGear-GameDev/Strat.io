/**
 * Экранный слой тумана войны (`fog.ts`) на 2D-canvas + `destination-out` + PixiJS `Sprite`.
 * Корректно вырезает любое число пересекающихся кругов обзора (база, Узлы, дроны) без артефактов `Graphics.cut()`.
 */
import { Sprite, Texture } from "pixi.js";

/** Масштаб offscreen-канваса тумана (0.5 = четверть пикселей, плавно и быстро на мобильных GPU). */
const FOG_RESOLUTION_SCALE = 0.5;
const FOG_FILL_STYLE = "rgba(8, 10, 15, 0.56)";

/** Управляет спрайтом и offscreen-канвасом тумана войны поверх контейнера `world`. */
export class FogOverlay {
  readonly sprite: Sprite;
  private readonly canvas: HTMLCanvasElement;
  private readonly ctx: CanvasRenderingContext2D;
  private readonly texture: Texture;

  constructor(viewW: number, viewH: number) {
    this.canvas = document.createElement("canvas");
    this.canvas.width = Math.max(1, Math.round(viewW * FOG_RESOLUTION_SCALE));
    this.canvas.height = Math.max(1, Math.round(viewH * FOG_RESOLUTION_SCALE));

    const ctx = this.canvas.getContext("2d");
    if (!ctx) {
      throw new Error("2D context unavailable for FogOverlay");
    }
    this.ctx = ctx;

    this.texture = Texture.from(this.canvas);
    this.sprite = new Sprite(this.texture);
    this.sprite.width = viewW;
    this.sprite.height = viewH;
    this.sprite.eventMode = "none";
  }

  /**
   * Перерисовывает маску тумана по кругам обзора `[wx, wy, wr, ...]` с учётом текущей камеры.
   */
  draw(
    viewW: number,
    viewH: number,
    camOffsetX: number,
    camOffsetY: number,
    camZoom: number,
    visionCircles: ReadonlyArray<number>,
  ): void {
    const cw = Math.max(1, Math.round(viewW * FOG_RESOLUTION_SCALE));
    const ch = Math.max(1, Math.round(viewH * FOG_RESOLUTION_SCALE));
    if (this.canvas.width !== cw || this.canvas.height !== ch) {
      this.canvas.width = cw;
      this.canvas.height = ch;
    }
    this.sprite.width = viewW;
    this.sprite.height = viewH;

    const ctx = this.ctx;
    ctx.globalCompositeOperation = "source-over";
    ctx.clearRect(0, 0, cw, ch);
    ctx.fillStyle = FOG_FILL_STYLE;
    ctx.fillRect(0, 0, cw, ch);

    ctx.globalCompositeOperation = "destination-out";
    for (let i = 0; i + 2 < visionCircles.length; i += 3) {
      const sx = (visionCircles[i] * camZoom + camOffsetX) * FOG_RESOLUTION_SCALE;
      const sy = (visionCircles[i + 1] * camZoom + camOffsetY) * FOG_RESOLUTION_SCALE;
      const sr = visionCircles[i + 2] * camZoom * FOG_RESOLUTION_SCALE;
      if (sr <= 1 || sx + sr < 0 || sy + sr < 0 || sx - sr > cw || sy - sr > ch) {
        continue;
      }
      const grad = ctx.createRadialGradient(sx, sy, sr * 0.72, sx, sy, sr);
      grad.addColorStop(0, "rgba(0, 0, 0, 1)");
      grad.addColorStop(1, "rgba(0, 0, 0, 0)");
      ctx.fillStyle = grad;
      ctx.beginPath();
      ctx.arc(sx, sy, sr, 0, Math.PI * 2);
      ctx.fill();
    }

    this.texture.source.update();
  }
}
