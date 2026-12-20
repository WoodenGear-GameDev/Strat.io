/**
 * Точка входа браузерного клиента Stratio.
 * Мгновенно монтирует лобби (`?dev=1` — прямой вход в матч),
 * а тяжёлый игровой движок (`game.ts`: PixiJS + WASM) подгружает отдельным ленивым чанком.
 */
import "./styles/hud.css";
import { mountLobby, type LobbyHandle, type StartMatchPayload } from "./lobby";

let gameModulePromise: Promise<typeof import("./game")> | null = null;
const loadGame = (): Promise<typeof import("./game")> => (gameModulePromise ??= import("./game"));

const isDevBypass = new URLSearchParams(window.location.search).get("dev") === "1";

if (isDevBypass) {
  void loadGame().then((game) => game.startMatch());
} else {
  let lobby: LobbyHandle | null = null;
  lobby = mountLobby(document.body, {
    onStartMatch: async (payload: StartMatchPayload) => {
      const game = await loadGame();
      await game.startMatch(payload, {
        onReady: () => lobby?.hide(),
        onReturnToLobby: (openRegister) => lobby?.show(openRegister),
      });
    },
  });
  // После первого рендера лобби предзагружаем игровой чанк + WASM в фоне.
  window.setTimeout(() => void loadGame().then((game) => game.preload()), 0);
}
