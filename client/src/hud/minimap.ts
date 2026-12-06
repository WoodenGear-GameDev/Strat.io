// Виджет миникарты в правом нижнем углу HUD.
// Отрисовка 1 в 1 повторяет визуальный стиль прототипа без игровой логики в TS.

import type { MinimapState } from "./types.js";

export interface MinimapHandle {
  canvas: HTMLCanvasElement;
  update: (state: MinimapState | undefined) => void;
  dispose: () => void;
}

const BORDER_PAD = 2;

function getMinimapRadius(viewportWidth: number): number {
  return viewportWidth <= 760 ? 44 : 58;
}

function drawMinimap(
  ctx: CanvasRenderingContext2D,
  r: number,
  state: MinimapState,
  now: number,
): void {
  const cx = r + BORDER_PAD;
  const cy = r + BORDER_PAD;
  const scale = r / Math.max(1, state.mapRadius);

  ctx.save();
  ctx.fillStyle = "rgba(18, 19, 22, 0.88)";
  ctx.strokeStyle = "#434954";
  ctx.lineWidth = 2;
  ctx.beginPath();
  ctx.arc(cx, cy, r, 0, Math.PI * 2);
  ctx.fill();
  ctx.stroke();

  // Кольца на миникарте: 1-е центр, 2-е среднее, 3-е внешнее
  const ring1R = state.ring1Radius * scale;
  const ring2R = state.ring2Radius * scale;
  ctx.fillStyle = "rgba(129, 201, 149, 0.08)";
  ctx.beginPath();
  ctx.arc(cx, cy, ring1R, 0, Math.PI * 2);
  ctx.fill();

  ctx.strokeStyle = "rgba(129, 201, 149, 0.26)";
  ctx.lineWidth = 1;
  ctx.beginPath();
  ctx.arc(cx, cy, ring1R, 0, Math.PI * 2);
  ctx.stroke();
  ctx.strokeStyle = "rgba(186, 165, 224, 0.30)";
  ctx.beginPath();
  ctx.arc(cx, cy, ring2R, 0, Math.PI * 2);
  ctx.stroke();

  // Зоны крупного боя («красный туман»)
  if (state.heatZones) {
    for (const h of state.heatZones) {
      const hx = cx + h.x * scale;
      const hy = cy + h.y * scale;
      const norm = Math.max(0.15, Math.min(1, h.intensity));
      const hr = 4 + norm * 8;
      const grad = ctx.createRadialGradient(hx, hy, 1, hx, hy, hr);
      grad.addColorStop(0, `rgba(255, 118, 87, ${(0.76 * norm).toFixed(2)})`);
      grad.addColorStop(1, "rgba(255, 118, 87, 0)");
      ctx.fillStyle = grad;
      ctx.beginPath();
      ctx.arc(hx, hy, hr, 0, Math.PI * 2);
      ctx.fill();
    }
  }

  // Глобальные точки интереса: аттракторы и телеграфы возрождения
  if (state.attractors) {
    const attrPulse = (now % 1800) / 1800;
    for (const a of state.attractors) {
      const ax = cx + a.x * scale;
      const ay = cy + a.y * scale;
      if (a.isRespawning) {
        ctx.strokeStyle = `rgba(124, 242, 212, ${((1 - attrPulse) * 0.9).toFixed(2)})`;
        ctx.lineWidth = 1.5;
        ctx.beginPath();
        ctx.arc(ax, ay, 3 + attrPulse * 9, 0, Math.PI * 2);
        ctx.stroke();

        ctx.strokeStyle = "#7cf2d4";
        ctx.lineWidth = 1.4;
        ctx.beginPath();
        ctx.moveTo(ax, ay - 4);
        ctx.lineTo(ax + 4, ay);
        ctx.lineTo(ax, ay + 4);
        ctx.lineTo(ax - 4, ay);
        ctx.closePath();
        ctx.stroke();
        continue;
      }

      ctx.strokeStyle = `rgba(255, 209, 102, ${((1 - attrPulse) * 0.9).toFixed(2)})`;
      ctx.lineWidth = 1.5;
      ctx.beginPath();
      ctx.arc(ax, ay, 3 + attrPulse * 8, 0, Math.PI * 2);
      ctx.stroke();

      ctx.fillStyle = "#ffd166";
      ctx.beginPath();
      ctx.moveTo(ax, ay - 4);
      ctx.lineTo(ax + 4, ay);
      ctx.lineTo(ax, ay + 4);
      ctx.lineTo(ax - 4, ay);
      ctx.closePath();
      ctx.fill();
    }
  }

  // Вспышки телепорта
  if (state.teleportFlashes) {
    for (const f of state.teleportFlashes) {
      const prog = Math.max(0, Math.min(1, f.progress));
      const fx = cx + f.x * scale;
      const fy = cy + f.y * scale;
      ctx.strokeStyle = `rgba(186, 165, 224, ${(1 - prog).toFixed(2)})`;
      ctx.lineWidth = 1.6;
      ctx.beginPath();
      ctx.arc(fx, fy, 3 + ((prog * 14) % 9), 0, Math.PI * 2);
      ctx.stroke();
    }
  }

  // Видимые базы и лидеры топ-3
  for (const b of state.bases) {
    const zx = cx + b.x * scale;
    const zy = cy + b.y * scale;
    const dotR = Math.max(3, b.radius * scale);
    const rank = b.topRank ?? 0;

    if (rank > 0) {
      ctx.strokeStyle = rank === 1 ? "#ffd166" : rank === 2 ? "#e2e8f0" : "#e09f67";
      ctx.lineWidth = rank === 1 ? 2.2 : 1.6;
      ctx.beginPath();
      ctx.arc(zx, zy, dotR + 2.5, 0, Math.PI * 2);
      ctx.stroke();
    }

    ctx.fillStyle = b.isOwn
      ? "#a8c7fa"
      : rank === 1
        ? "#ffd166"
        : b.isHive
          ? "#4ade80"
          : "#f28b82";
    ctx.beginPath();
    ctx.arc(zx, zy, dotR, 0, Math.PI * 2);
    ctx.fill();
  }

  // Маркеры нарушителей колец
  if (state.intruders) {
    for (const u of state.intruders) {
      const ux = cx + u.x * scale;
      const uy = cy + u.y * scale;
      ctx.fillStyle = u.tier >= 2 ? "#ff4438" : "#ff9248";
      ctx.beginPath();
      ctx.arc(ux, uy, u.tier >= 2 ? 2.6 : 2.0, 0, Math.PI * 2);
      ctx.fill();
    }
  }

  // Перекрестие камеры
  const camMx = cx + state.camX * scale;
  const camMy = cy + state.camY * scale;
  ctx.strokeStyle = "#e3e5e8";
  ctx.lineWidth = 1;
  ctx.strokeRect(camMx - 5, camMy - 4, 10, 8);
  ctx.restore();
}

export function createMinimapWidget(): MinimapHandle {
  const canvas = document.createElement("canvas");
  canvas.className = "hud-minimap hud-hidden";
  const ctx = canvas.getContext("2d");

  let lastState: MinimapState | undefined;
  let currentRadius = 0;
  let rafId = 0;

  const syncSize = (): number => {
    const r = getMinimapRadius(window.innerWidth);
    const size = (r + BORDER_PAD) * 2;
    const dpr = Math.max(1, window.devicePixelRatio || 1);
    if (
      r !== currentRadius ||
      canvas.width !== Math.round(size * dpr) ||
      canvas.height !== Math.round(size * dpr)
    ) {
      currentRadius = r;
      canvas.width = Math.round(size * dpr);
      canvas.height = Math.round(size * dpr);
      canvas.style.width = `${size}px`;
      canvas.style.height = `${size}px`;
      if (ctx) {
        ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      }
    }
    return r;
  };

  const render = (): void => {
    if (!lastState || !ctx) {
      return;
    }
    const r = syncSize();
    const size = (r + BORDER_PAD) * 2;
    ctx.clearRect(0, 0, size, size);
    drawMinimap(ctx, r, lastState, performance.now());
  };

  const stopLoop = (): void => {
    if (rafId !== 0) {
      cancelAnimationFrame(rafId);
      rafId = 0;
    }
  };

  const tick = (): void => {
    rafId = 0;
    if (!lastState) {
      return;
    }
    render();
    rafId = requestAnimationFrame(tick);
  };

  const startLoop = (): void => {
    if (rafId === 0) {
      rafId = requestAnimationFrame(tick);
    }
  };

  const onResize = (): void => {
    if (lastState) {
      render();
    }
  };

  window.addEventListener("resize", onResize);

  return {
    canvas,
    update(state: MinimapState | undefined): void {
      lastState = state;
      if (!state) {
        stopLoop();
        canvas.classList.add("hud-hidden");
        return;
      }
      canvas.classList.remove("hud-hidden");
      render();
      startLoop();
    },
    dispose(): void {
      stopLoop();
      window.removeEventListener("resize", onResize);
      canvas.remove();
    },
  };
}
