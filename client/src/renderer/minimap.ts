/**
 * Тактическая миникарта (`minimap.ts`, 2D Canvas, HiDPI).
 * Рисует 3 кольца, оси радара, мягкий красный туман, Аттракторы, свою базу,
 * цель отряда и круглую рамку камеры.
 */
import type { ArenaConfigView, MinimapView } from "../wasm-pkg/stratio_wasm";
import { ATTRACTOR_RING_COLORS_CSS } from "./palette";

const MOBILE_QUERY = "(max-width: 760px)";

export interface MinimapHandle {
  draw(data: MinimapView): void;
}

/** Монтирует HiDPI-радар на `<canvas id="minimap">` внутри `.minimap-card`. */
export function mountMinimap(canvas: HTMLCanvasElement, arena: ArenaConfigView): MinimapHandle {
  const ctx = canvas.getContext("2d");
  const wrap = canvas.parentElement;
  if (wrap) {
    wrap.addEventListener("click", () => {
      if (window.matchMedia(MOBILE_QUERY).matches) {
        wrap.classList.toggle("expanded");
      }
    });
  }

  let cssSize = 140;
  let lastDpr = 0;

  const ensureResolution = (): number => {
    const nextCss = Math.max(48, Math.round(canvas.clientWidth || cssSize));
    const dpr = Math.min(window.devicePixelRatio || 1, 3);
    const targetPx = Math.round(nextCss * dpr);
    if (canvas.width !== targetPx || canvas.height !== targetPx || lastDpr !== dpr) {
      canvas.width = targetPx;
      canvas.height = targetPx;
      cssSize = nextCss;
      lastDpr = dpr;
    }
    if (ctx) {
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    }
    return nextCss;
  };

  const draw = (data: MinimapView): void => {
    if (!ctx) {
      return;
    }
    const size = ensureResolution();
    const half = size * 0.5;
    const radius = half - 0.5;
    const scale = (radius - 1.5) / arena.map_radius;
    const compact = size < 96;

    ctx.clearRect(0, 0, size, size);

    // Спокойный тёмный диск радара в тон арены.
    ctx.fillStyle = "rgba(18, 20, 24, 0.9)";
    ctx.beginPath();
    ctx.arc(half, half, radius, 0, Math.PI * 2);
    ctx.fill();

    // Еле заметное перекрестие осей.
    ctx.strokeStyle = "rgba(255, 255, 255, 0.04)";
    ctx.lineWidth = 1;
    ctx.beginPath();
    ctx.moveTo(half - radius + 3, half);
    ctx.lineTo(half + radius - 3, half);
    ctx.moveTo(half, half - radius + 3);
    ctx.lineTo(half, half + radius - 3);
    ctx.stroke();

    // Кольцо 1 и Кольцо 2 (мягкие непересекающиеся заливки), а также контрастные линии колец.
    ctx.fillStyle = "rgba(129, 201, 149, 0.05)";
    ctx.beginPath();
    ctx.arc(half, half, arena.ring1_radius * scale, 0, Math.PI * 2);
    ctx.fill();
    ctx.fillStyle = "rgba(186, 165, 224, 0.04)";
    ctx.beginPath();
    ctx.arc(half, half, arena.ring2_radius * scale, 0, Math.PI * 2);
    ctx.arc(half, half, arena.ring1_radius * scale, 0, Math.PI * 2, true);
    ctx.fill("evenodd");
    drawRing(ctx, half, arena.ring1_radius * scale, "rgba(129, 201, 149, 0.50)");
    drawRing(ctx, half, arena.ring2_radius * scale, "rgba(186, 165, 224, 0.45)");
    drawRing(ctx, half, arena.map_radius * scale, "rgba(157, 163, 174, 0.40)");

    // Деликатные пятна красного тумана.
    const fogR = compact ? 5 : 8;
    for (const f of data.red_fog) {
      const fx = half + f.x * scale;
      const fy = half + f.y * scale;
      const grad = ctx.createRadialGradient(fx, fy, 1, fx, fy, fogR);
      grad.addColorStop(0, "rgba(242, 139, 130, 0.24)");
      grad.addColorStop(1, "rgba(242, 139, 130, 0)");
      ctx.fillStyle = grad;
      ctx.beginPath();
      ctx.arc(fx, fy, fogR, 0, Math.PI * 2);
      ctx.fill();
    }

    // Аттракторы (телеграф и живой рисуются одинаково — сразу как активный ромб).
    for (const a of data.attractors) {
      const ax = half + a.x * scale;
      const ay = half + a.y * scale;
      const color = ATTRACTOR_RING_COLORS_CSS[a.ring] ?? "#38bdf8";
      const s = compact ? 3.6 : 4.8;
      ctx.beginPath();
      ctx.moveTo(ax, ay - s);
      ctx.lineTo(ax + s, ay);
      ctx.lineTo(ax, ay + s);
      ctx.lineTo(ax - s, ay);
      ctx.closePath();
      ctx.fillStyle = color;
      ctx.strokeStyle = "#ffffff";
      ctx.lineWidth = 1;
      ctx.fill();
      ctx.stroke();
    }

    // Своя база `#a8c7fa` с тонким контрастным ободком.
    const bx = half + data.base_x * scale;
    const by = half + data.base_y * scale;
    ctx.fillStyle = "#a8c7fa";
    ctx.strokeStyle = "#ffffff";
    ctx.lineWidth = compact ? 1 : 1.2;
    ctx.beginPath();
    ctx.arc(bx, by, compact ? 2.6 : 3.5, 0, Math.PI * 2);
    ctx.fill();
    ctx.stroke();

    // Янтарный крестик цели отряда `#e8c584`.
    if (data.target) {
      const tx = half + data.target[0] * scale;
      const ty = half + data.target[1] * scale;
      const cs = compact ? 2.4 : 3.4;
      ctx.strokeStyle = "#e8c584";
      ctx.lineWidth = 1.4;
      ctx.beginPath();
      ctx.moveTo(tx - cs, ty - cs);
      ctx.lineTo(tx + cs, ty + cs);
      ctx.moveTo(tx + cs, ty - cs);
      ctx.lineTo(tx - cs, ty + cs);
      ctx.stroke();
    }

    // Круглая полупрозрачная рамка текущей камеры.
    const cx = half + data.cam_x * scale;
    const cy = half + data.cam_y * scale;
    const camR = compact ? 7 : 11;
    ctx.fillStyle = "rgba(227, 229, 232, 0.08)";
    ctx.strokeStyle = "rgba(227, 229, 232, 0.72)";
    ctx.lineWidth = 1;
    ctx.beginPath();
    ctx.arc(cx, cy, camR, 0, Math.PI * 2);
    ctx.fill();
    ctx.stroke();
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
