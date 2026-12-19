/**
 * Оркестратор экрана лобби Stratio (`mountLobby`).
 * Объединяет `lobby.css`, панель авторизации/профиля (`auth_panel.ts`) и лидерборд (`rankings.ts`).
 * Подключается к `main.ts` и `ws.ts` на шаге B.3.2c.
 */

import "../styles/lobby.css";
import { mountAuthPanel } from "./auth_panel";
import { mountRankings } from "./rankings";

const DISSOLVE_MS = 400;

/** Параметры запуска матча, передаваемые наружу после успешного `POST /api/join`. */
export interface StartMatchPayload {
  wsUrl: string;
  joinToken: string;
  nickname: string;
  isGuest: boolean;
}

/** Колбэки экрана лобби. */
export interface LobbyCallbacks {
  onStartMatch: (payload: StartMatchPayload) => void;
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
  container.append(overlay);

  const auth = mountAuthPanel(overlay, {
    onJoin: ({ join, nickname, isGuest }) => {
      callbacks.onStartMatch({
        wsUrl: join.ws_url,
        joinToken: join.join_token,
        nickname,
        isGuest,
      });
    },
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
      rankings.hide();
      auth.show(openRegister ? "auth-register" : "lobby");
      void auth.refresh();
    },
    hide: () => {
      cancelHideTimer();
      overlay.classList.add("is-dissolved");
      // Прячем оверлей из layout только после завершения CSS-анимации растворения.
      hideTimer = window.setTimeout(() => {
        hideTimer = null;
        overlay.classList.add("hidden");
      }, DISSOLVE_MS);
    },
    refresh: () => auth.refresh(),
    destroy: () => {
      cancelHideTimer();
      auth.destroy();
      rankings.destroy();
      overlay.remove();
    },
  };
}
