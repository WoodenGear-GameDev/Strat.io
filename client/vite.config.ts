import { defineConfig } from "vite";

// В dev-режиме Vite сам проксирует `/ws` на локальный `stratio-game`
// (повторяет схему обратного прокси из docs/architecture.md).
const gameWsTarget = process.env["GAME_WS_TARGET"] ?? "ws://127.0.0.1:8081";

export default defineConfig({
  server: {
    host: "127.0.0.1",
    port: 5173,
    proxy: {
      "/ws": {
        target: gameWsTarget,
        ws: true,
      },
    },
  },
});
