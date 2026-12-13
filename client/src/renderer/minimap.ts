/**
 * Тактическая миникарта в углу экрана (`minimap.ts`, 2D Canvas).
 * Рисует 3 кольца, свою базу, цель отряда, Топ-3 лидеров, `intruder_ping` и красный туман.
 * Клик по миникарте фокусирует ближайшую свою точку (`База` / `Дроны`).
 */
import type { ClientApp } from "../wasm-pkg/stratio_wasm";

const PLAYER_CSS_COLORS: ReadonlyArray<string> = [
  "#38bdf8",
  "#f87171",
  "#4ade80",
  "#fbbf24",
  "#c084fc",
  "#fb923c",
  "#2dd4bf",
  "#f472b6",
];

const ATTRACTOR_CSS_COLORS: ReadonlyArray<string> = ["#38bdf8", "#f59e0b", "#e879f9"];

export interface MinimapHandle {
  draw(): void;
}

/** Привязывает отрисовку и клик миникарты к `<canvas id="minimap">`. */
export function mountMinimap(
  canvas: HTMLCanvasElement,
  engine: ClientApp,
  mapRadius: number,
  ring1Radius: number,
  ring2Radius: number,
  onCameraFocus: () => void,
): MinimapHandle {
  const ctx = canvas.getContext("2d");
  const size = canvas.width;
  const half = size * 0.5;
  const scale = (half - 6) / mapRadius;

  canvas.addEventListener("click", (event) => {
    const rect = canvas.getBoundingClientRect();
    const sx = ((event.clientX - rect.left) / rect.width) * size;
    const sy = ((event.clientY - rect.top) / rect.height) * size;
    const worldX = (sx - half) / scale;
    const worldY = (sy - half) / scale;
    engine.focus_minimap_world(worldX, worldY);
    onCameraFocus();
  });

  const draw = (): void => {
    if (!ctx) {
      return;
    }
    ctx.clearRect(0, 0, size, size);

    // Фон и 3 кольца арены.
    ctx.fillStyle = "rgba(8, 13, 24, 0.88)";
    ctx.beginPath();
    ctx.arc(half, half, half - 4, 0, Math.PI * 2);
    ctx.fill();

    drawRing(ctx, half, ring1Radius * scale, "rgba(56, 189, 248, 0.45)");
    drawRing(ctx, half, ring2Radius * scale, "rgba(245, 158, 11, 0.45)");
    drawRing(ctx, half, mapRadius * scale, "rgba(239, 68, 68, 0.7)");

    const data = engine.minimap_flat();
    if (data.length < 8) {
      return;
    }

    let idx = 0;
    const baseX = data[idx++];
    const baseY = data[idx++];
    const hasTarget = data[idx++] > 0.5;
    const targetX = data[idx++];
    const targetY = data[idx++];

    const topCount = Math.round(data[idx++]);
    const topStart = idx;
    idx += topCount * 4;

    const pingCount = Math.round(data[idx++]);
    const pingStart = idx;
    idx += pingCount * 3;

    const fogCount = Math.round(data[idx++]);
    const fogStart = idx;

    // 1. Пятна «красного тумана» (активный бой).
    ctx.fillStyle = "rgba(239, 68, 68, 0.35)";
    for (let i = 0; i < fogCount; i += 1) {
      const fx = half + data[fogStart + i * 2] * scale;
      const fy = half + data[fogStart + i * 2 + 1] * scale;
      ctx.beginPath();
      ctx.arc(fx, fy, 7, 0, Math.PI * 2);
      ctx.fill();
    }

    // 2. Засветки `intruder_ping` (высокотировые дроны во внутренних кольцах).
    for (let i = 0; i < pingCount; i += 1) {
      const px = half + data[pingStart + i * 3] * scale;
      const py = half + data[pingStart + i * 3 + 1] * scale;
      ctx.fillStyle = "#f97316";
      ctx.beginPath();
      ctx.arc(px, py, 2.5, 0, Math.PI * 2);
      ctx.fill();
    }

    // 3. Маркеры Топ-3 лидеров (золотой ободок).
    for (let i = 0; i < topCount; i += 1) {
      const lx = half + data[topStart + i * 4] * scale;
      const ly = half + data[topStart + i * 4 + 1] * scale;
      const colorId = Math.round(data[topStart + i * 4 + 2]);
      ctx.fillStyle = PLAYER_CSS_COLORS[colorId % PLAYER_CSS_COLORS.length] ?? "#fbbf24";
      ctx.strokeStyle = "#fde047";
      ctx.lineWidth = 1.5;
      ctx.beginPath();
      ctx.arc(lx, ly, 4.5, 0, Math.PI * 2);
      ctx.fill();
      ctx.stroke();
    }

    // 3.5. Аттракторы и их 20-секундные телеграфы (ромб цветом кольца поверх тумана).
    const attractors = engine.attractors_flat();
    for (let i = 0; i + 5 < attractors.length; i += 6) {
      const ax = half + attractors[i] * scale;
      const ay = half + attractors[i + 1] * scale;
      const isTelegraph = attractors[i + 4] > 0;
      const ring = Math.round(attractors[i + 5]);
      const color = ATTRACTOR_CSS_COLORS[ring] ?? "#38bdf8";
      const s = isTelegraph ? 4.5 : 5.5;
      ctx.beginPath();
      ctx.moveTo(ax, ay - s);
      ctx.lineTo(ax + s, ay);
      ctx.lineTo(ax, ay + s);
      ctx.lineTo(ax - s, ay);
      ctx.closePath();
      if (isTelegraph) {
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

    // 4. Своя база (белая точка) и цель отряда (голубой крестик).
    ctx.fillStyle = "#ffffff";
    ctx.beginPath();
    ctx.arc(half + baseX * scale, half + baseY * scale, 4, 0, Math.PI * 2);
    ctx.fill();

    if (hasTarget) {
      const tx = half + targetX * scale;
      const ty = half + targetY * scale;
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
