/**
 * Тактическая миникарта в углу экрана (`minimap.ts`, 2D Canvas).
 * Рисует 3 кольца, свою базу, цель отряда, Топ-3 лидеров, `intruder_ping` и красный туман.
 */
import type { ClientApp } from "../wasm-pkg/stratio_wasm";
import { playerColorCss } from "./palette";
import type { ArenaConfig, MinimapView } from "./types";

export interface MinimapHandle {
  draw(): void;
}

/** Привязывает отрисовку и клик миникарты к `<canvas id="minimap">`. */
export function mountMinimap(
  canvas: HTMLCanvasElement,
  engine: ClientApp,
  arena: ArenaConfig,
): MinimapHandle {
  const ctx = canvas.getContext("2d");
  const size = canvas.width;
  const half = size * 0.5;
  const scale = (half - 6) / arena.map_radius;

  canvas.addEventListener("click", (event) => {
    const rect = canvas.getBoundingClientRect();
    const sx = ((event.clientX - rect.left) / rect.width) * size;
    const sy = ((event.clientY - rect.top) / rect.height) * size;
    engine.focus_minimap_world((sx - half) / scale, (sy - half) / scale);
  });

  const draw = (): void => {
    if (!ctx) {
      return;
    }
    ctx.clearRect(0, 0, size, size);

    ctx.fillStyle = "rgba(8, 13, 24, 0.88)";
    ctx.beginPath();
    ctx.arc(half, half, half - 4, 0, Math.PI * 2);
    ctx.fill();

    drawRing(ctx, half, arena.ring1_radius * scale, "rgba(56, 189, 248, 0.45)");
    drawRing(ctx, half, arena.ring2_radius * scale, "rgba(245, 158, 11, 0.45)");
    drawRing(ctx, half, arena.map_radius * scale, "rgba(239, 68, 68, 0.7)");

    const data = engine.minimap() as MinimapView;

    ctx.fillStyle = "rgba(239, 68, 68, 0.35)";
    for (const f of data.red_fog) {
      ctx.beginPath();
      ctx.arc(half + f.x * scale, half + f.y * scale, 7, 0, Math.PI * 2);
      ctx.fill();
    }

    ctx.fillStyle = "#f97316";
    for (const p of data.intruder_pings) {
      ctx.beginPath();
      ctx.arc(half + p.x * scale, half + p.y * scale, 2.5, 0, Math.PI * 2);
      ctx.fill();
    }

    ctx.strokeStyle = "#fde047";
    ctx.lineWidth = 1.5;
    for (const m of data.top_leaders) {
      ctx.fillStyle = playerColorCss(m.color_id);
      ctx.beginPath();
      ctx.arc(half + m.x * scale, half + m.y * scale, 4.5, 0, Math.PI * 2);
      ctx.fill();
      ctx.stroke();
    }

    ctx.fillStyle = "#ffffff";
    ctx.beginPath();
    ctx.arc(half + data.base_x * scale, half + data.base_y * scale, 4, 0, Math.PI * 2);
    ctx.fill();

    if (data.target) {
      const tx = half + data.target[0] * scale;
      const ty = half + data.target[1] * scale;
      ctx.strokeStyle = "#38bdf8";
      ctx.lineWidth = 1.5;
      ctx.beginPath();
      ctx.moveTo(tx - 4, ty);
      ctx.lineTo(tx + 4, ty);
      ctx.moveTo(tx, ty - 4);
      ctx.lineTo(tx, ty + 4);
      ctx.stroke();
    }
  };

  return { draw };
}

function drawRing(ctx: CanvasRenderingContext2D, center: number, r: number, color: string): void {
  ctx.strokeStyle = color;
  ctx.lineWidth = 1;
  ctx.beginPath();
  ctx.arc(center, center, r, 0, Math.PI * 2);
  ctx.stroke();
}
