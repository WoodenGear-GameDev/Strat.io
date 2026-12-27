/**
 * Точка входа браузерного клиента Stratio.
 * Мгновенно монтирует лобби (`?dev=1` — прямой вход в матч),
 * а тяжёлый игровой движок (`game.ts`: PixiJS + WASM) подгружает отдельным ленивым чанком.
 */
import "./styles/hud.css";
import { mountLobby, type LobbyHandle, type StartMatchPayload } from "./lobby";
import { initPwaUpdater } from "./pwa";

let gameModulePromise: Promise<typeof import("./game")> | null = null;
const loadGame = (): Promise<typeof import("./game")> => (gameModulePromise ??= import("./game"));

let matchActive = false;
const pwa = initPwaUpdater({ isInMatch: () => matchActive });

const isDevBypass = new URLSearchParams(window.location.search).get("dev") === "1";

if (isDevBypass) {
  void loadGame().then((game) =>
    game.startMatch(undefined, {
      onReady: () => {
        matchActive = true;
      },
      onBeforeRespawn: () => pwa.applyPendingUpdate(),
      onProtocolMismatch: () => void pwa.forceUpdateForProtocolMismatch(),
    }),
  );
} else {
  let lobby: LobbyHandle | null = null;
  lobby = mountLobby(document.body, {
    onStartMatch: async (payload: StartMatchPayload) => {
      const game = await loadGame();
      await game.startMatch(payload, {
        onReady: () => {
          matchActive = true;
          lobby?.hide();
        },
        onReturnToLobby: (openRegister) => {
          matchActive = false;
          if (pwa.applyPendingUpdate()) return;
          lobby?.show(openRegister);
          pwa.checkForUpdates();
        },
        onBeforeRespawn: () => pwa.applyPendingUpdate(),
        onProtocolMismatch: () => void pwa.forceUpdateForProtocolMismatch(),
      });
    },
  });
  // После первого рендера лобби предзагружаем игровой чанк + WASM в фоне.
  window.setTimeout(() => void loadGame().then((game) => game.preload()), 0);
}
