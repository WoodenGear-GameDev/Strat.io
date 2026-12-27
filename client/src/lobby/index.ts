/**
 * Оркестратор экрана лобби Stratio (`mountLobby`).
 * Объединяет `lobby.css`, панель авторизации/профиля (`auth_panel.ts`) и лидерборд (`rankings.ts`).
 * Подключается к `main.ts` и `ws.ts` на шаге B.3.2c.
 */

import "../styles/lobby.css";
import { mountAuthPanel } from "./auth_panel";
import { mountRankings } from "./rankings";

const DISSOLVE_MS = 400;

/** Параметры запуска матча (онлайн через `stratio-game` или локальный оффлайн-мир). */
export type StartMatchPayload =
  | {
      mode: "online";
      wsUrl: string;
      joinToken: string;
      nickname: string;
      isGuest: boolean;
    }
  | {
      mode: "local";
      nickname: string;
      freshWorld: boolean;
    };

/** Колбэки экрана лобби. */
export interface LobbyCallbacks {
  onStartMatch: (payload: StartMatchPayload) => void | Promise<void>;
}

/** Управление экраном лобби из `main.ts`. */
export interface LobbyHandle {
  show: (openRegister?: boolean) => void;
  hide: () => void;
  refresh: () => Promise<void>;
  destroy: () => void;
}

/**
 * Монтирует оверлей лобби в `container`, внутри которого по очереди отображаются
 * главное лобби / модалка входа / профиль (`auth_panel`) или глобальный лидерборд (`rankings`).
 */
export function mountLobby(container: HTMLElement, callbacks: LobbyCallbacks): LobbyHandle {
  let hideTimer: number | null = null;

  const overlay = document.createElement("div");
  overlay.className = "lobby-overlay";
  // Не пропускаем клавиши из полей ввода лобби к глобальным хоткеям арены на `window`.
  const stopKeys = (e: KeyboardEvent): void => e.stopPropagation();
  overlay.addEventListener("keydown", stopKeys);
  overlay.addEventListener("keyup", stopKeys);
  const bgCanvas = document.createElement("canvas");
  bgCanvas.className = "lobby-arena-canvas";
  overlay.append(bgCanvas);
  container.append(overlay);

  const bgAnim = startLobbyArenaBg(bgCanvas);

  const auth = mountAuthPanel(overlay, {
    onJoin: ({ join, nickname, isGuest }) =>
      callbacks.onStartMatch({
        mode: "online",
        wsUrl: join.ws_url,
        joinToken: join.join_token,
        nickname,
        isGuest,
      }),
    onStartLocal: ({ nickname, freshWorld }) =>
      callbacks.onStartMatch({
        mode: "local",
        nickname,
        freshWorld,
      }),
    onOpenLeaderboard: () => {
      auth.hide();
      rankings.show();
    },
  });

  const rankings = mountRankings(overlay, {
    onClose: () => auth.show("lobby"),
  });

  const cancelHideTimer = (): void => {
    if (hideTimer !== null) {
      window.clearTimeout(hideTimer);
      hideTimer = null;
    }
  };

  return {
    show: (openRegister = false) => {
      cancelHideTimer();
      overlay.classList.remove("hidden", "is-dissolved");
      bgAnim.start();
      rankings.hide();
      auth.show(openRegister ? "auth-register" : "lobby");
      void auth.refresh();
    },
    hide: () => {
      cancelHideTimer();
      overlay.classList.add("is-dissolved");
      // Прячем оверлей из layout и останавливаем фон после завершения CSS-анимации растворения.
      hideTimer = window.setTimeout(() => {
        hideTimer = null;
        overlay.classList.add("hidden");
        bgAnim.stop();
      }, DISSOLVE_MS);
    },
    refresh: () => auth.refresh(),
    destroy: () => {
      cancelHideTimer();
      bgAnim.stop();
      auth.destroy();
      rankings.destroy();
      overlay.remove();
    },
  };
}

/** Лёгкий декоративный фон арены (гекс-сетка, 3 кольца, 8 дронов) для экрана лобби. */
function startLobbyArenaBg(canvas: HTMLCanvasElement): { start: () => void; stop: () => void } {
  const ctx = canvas.getContext("2d");
  if (!ctx) return { start: () => {}, stop: () => {} };

  const drones = [
    { ring: 110, angle: 0.4, speed: 0.28, size: 7 },
    { ring: 110, angle: 2.5, speed: 0.28, size: 7 },
    { ring: 110, angle: 4.6, speed: 0.28, size: 7 },
    { ring: 195, angle: 1.1, speed: -0.18, size: 8 },
    { ring: 195, angle: 4.2, speed: -0.18, size: 8 },
    { ring: 280, angle: 0.8, speed: 0.12, size: 9 },
    { ring: 280, angle: 2.9, speed: 0.12, size: 9 },
    { ring: 280, angle: 5.0, speed: 0.12, size: 9 },
  ];

  let rafId: number | null = null;
  let lastTime = performance.now();

  const draw = (now: number): void => {
    const dt = Math.min(0.05, (now - lastTime) / 1000);
    lastTime = now;

    const rect = canvas.getBoundingClientRect();
    const dpr = window.devicePixelRatio || 1;
    const targetW = Math.round(rect.width * dpr);
    const targetH = Math.round(rect.height * dpr);
    if (canvas.width !== targetW || canvas.height !== targetH) {
      canvas.width = targetW;
      canvas.height = targetH;
    }
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);

    const w = rect.width;
    const h = rect.height;
    const cx = w * 0.5;
    const cy = h * 0.5;
    ctx.clearRect(0, 0, w, h);

    ctx.strokeStyle = "rgba(168, 199, 250, 0.11)";
    ctx.lineWidth = 1;
    const r = 34;
    const dx = r * 1.5;
    const dy = r * Math.sqrt(3);
    for (let col = -1; col < w / dx + 2; col++) {
      for (let row = -1; row < h / dy + 2; row++) {
        const hx = col * dx;
        const hy = row * dy + (col % 2 ? dy / 2 : 0);
        ctx.beginPath();
        for (let i = 0; i < 6; i++) {
          const a = (Math.PI / 3) * i;
          const px = hx + r * Math.cos(a);
          const py = hy + r * Math.sin(a);
          if (i === 0) ctx.moveTo(px, py);
          else ctx.lineTo(px, py);
        }
        ctx.closePath();
        ctx.stroke();
      }
    }

    for (const rad of [110, 195, 280]) {
      ctx.beginPath();
      ctx.arc(cx, cy, rad, 0, Math.PI * 2);
      ctx.lineWidth = 1.2;
      ctx.strokeStyle = "rgba(168, 199, 250, 0.22)";
      ctx.setLineDash([6, 8]);
      ctx.stroke();
      ctx.setLineDash([]);
    }

    for (const d of drones) {
      d.angle += d.speed * dt;
      const x = cx + Math.cos(d.angle) * d.ring;
      const y = cy + Math.sin(d.angle) * d.ring;
      const heading = d.angle + (d.speed > 0 ? Math.PI / 2 : -Math.PI / 2);

      ctx.save();
      ctx.translate(x, y);
      ctx.rotate(heading);
      ctx.beginPath();
      ctx.moveTo(d.size * 1.3, 0);
      ctx.lineTo(-d.size, -d.size * 0.75);
      ctx.lineTo(-d.size * 0.55, 0);
      ctx.lineTo(-d.size, d.size * 0.75);
      ctx.closePath();
      ctx.fillStyle = "rgba(168, 199, 250, 0.85)";
      ctx.fill();
      ctx.restore();
    }

    rafId = window.requestAnimationFrame(draw);
  };

  const start = (): void => {
    if (rafId !== null) return;
    lastTime = performance.now();
    rafId = window.requestAnimationFrame(draw);
  };

  const stop = (): void => {
    if (rafId === null) return;
    window.cancelAnimationFrame(rafId);
    rafId = null;
  };

  start();
  return { start, stop };
}
