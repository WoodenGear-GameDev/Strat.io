/**
 * Тактическая миникарта в правом нижнем углу (`minimap.ts`, 2D Canvas, строго read-only).
 * Рисует 3 кольца, градиенты красного тумана, Топ-3 с ободками золото/серебро/бронза,
 * `intruder_ping`, Аттракторы, свою базу, цель отряда и прицел текущей камеры.
 */
import type { ArenaConfigView, MinimapView } from "../wasm-pkg/stratio_wasm";
import { ATTRACTOR_RING_COLORS_CSS, playerColorCss } from "./palette";

const TOP3_RIMS = ["#ffd166", "#e2e8f0", "#e09f67"];

export interface MinimapHandle {
  draw(data: MinimapView): void;
}

/** Монтирует строго read-only миникарту на `<canvas id="minimap">`. */
export function mountMinimap(canvas: HTMLCanvasElement, arena: ArenaConfigView): MinimapHandle {
  const ctx = canvas.getContext("2d");
  const size = canvas.width;
  const half = size * 0.5;
  const radius = half - 3;
  const scale = (radius - 2) / arena.map_radius;

  const draw = (data: MinimapView): void => {
    if (!ctx) {
      return;
    }
    ctx.clearRect(0, 0, size, size);

    // Фон миникарты и рамка `#434954`.
    ctx.fillStyle = "rgba(18, 19, 22, 0.88)";
    ctx.beginPath();
    ctx.arc(half, half, radius, 0, Math.PI * 2);
    ctx.fill();
    ctx.strokeStyle = "#434954";
    ctx.lineWidth = 1.5;
    ctx.stroke();

    // Кольцо 1 (с мягкой заливкой `0.08`), Кольцо 2 и внешняя граница.
    ctx.fillStyle = "rgba(129, 201, 149, 0.08)";
    ctx.beginPath();
    ctx.arc(half, half, arena.ring1_radius * scale, 0, Math.PI * 2);
    ctx.fill();
    drawRing(ctx, half, arena.ring1_radius * scale, "rgba(129, 201, 149, 0.48)");
    drawRing(ctx, half, arena.ring2_radius * scale, "rgba(186, 165, 224, 0.45)");
    drawRing(ctx, half, arena.map_radius * scale, "rgba(201, 91, 98, 0.65)");

    // Градиентные пятна красного тумана.
    for (const f of data.red_fog) {
      const fx = half + f.x * scale;
      const fy = half + f.y * scale;
      const grad = ctx.createRadialGradient(fx, fy, 1, fx, fy, 9);
      grad.addColorStop(0, "rgba(242, 139, 130, 0.55)");
      grad.addColorStop(1, "rgba(242, 139, 130, 0)");
      ctx.fillStyle = grad;
      ctx.beginPath();
      ctx.arc(fx, fy, 9, 0, Math.PI * 2);
      ctx.fill();
    }

    // Оранжево-красные точки `intruder_ping`.
    ctx.fillStyle = "#ff6b4a";
    for (const p of data.intruder_pings) {
      ctx.beginPath();
      ctx.arc(half + p.x * scale, half + p.y * scale, 2.5, 0, Math.PI * 2);
      ctx.fill();
    }

    // Топ-3 лидеров с ободками золото / серебро / бронза.
    ctx.lineWidth = 1.8;
    for (let i = 0; i < data.top_leaders.length; i += 1) {
      const m = data.top_leaders[i];
      ctx.fillStyle = playerColorCss(m.color_id);
      ctx.strokeStyle = TOP3_RIMS[i] ?? TOP3_RIMS[2];
      ctx.beginPath();
      ctx.arc(half + m.x * scale, half + m.y * scale, 4.2, 0, Math.PI * 2);
      ctx.fill();
      ctx.stroke();
    }

    // Аттракторы и их 20-секундные телеграфы (ромб цветом кольца поверх тумана).
    for (const a of data.attractors) {
      const ax = half + a.x * scale;
      const ay = half + a.y * scale;
      const color = ATTRACTOR_RING_COLORS_CSS[a.ring] ?? "#38bdf8";
      const s = a.is_telegraph ? 4.5 : 5.5;
      ctx.beginPath();
      ctx.moveTo(ax, ay - s);
      ctx.lineTo(ax + s, ay);
      ctx.lineTo(ax, ay + s);
      ctx.lineTo(ax - s, ay);
      ctx.closePath();
      if (a.is_telegraph) {
        ctx.strokeStyle = color;
        ctx.lineWidth = 1.5;
        ctx.stroke();
      } else {
        ctx.fillStyle = color;
        ctx.strokeStyle = "#ffffff";
        ctx.lineWidth = 1.2;
        ctx.fill();
        ctx.stroke();
      }
    }

    // Своя база `#a8c7fa`.
    ctx.fillStyle = "#a8c7fa";
    ctx.beginPath();
    ctx.arc(half + data.base_x * scale, half + data.base_y * scale, 3.8, 0, Math.PI * 2);
    ctx.fill();

    // Янтарный крестик цели отряда `#e8c584`.
    if (data.target) {
      const tx = half + data.target[0] * scale;
      const ty = half + data.target[1] * scale;
      ctx.strokeStyle = "#e8c584";
      ctx.lineWidth = 1.6;
      ctx.beginPath();
      ctx.moveTo(tx - 4, ty - 4);
      ctx.lineTo(tx + 4, ty + 4);
      ctx.moveTo(tx + 4, ty - 4);
      ctx.lineTo(tx - 4, ty + 4);
      ctx.stroke();
    }

    // Прямоугольник-прицел текущей камеры (`10×8` `#e3e5e8`).
    const cx = half + data.cam_x * scale;
    const cy = half + data.cam_y * scale;
    ctx.strokeStyle = "#e3e5e8";
    ctx.lineWidth = 1.2;
    ctx.strokeRect(cx - 5, cy - 4, 10, 8);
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
