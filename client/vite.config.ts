/**
 * Конфигурация Vite + `vite-plugin-pwa` для Stratio.
 * Обеспечивает установку как PWA, мгновенный запуск из Workbox precache (включая `.wasm`)
 * и генерацию `dist/version.json` с уникальным `buildId` для мгновенного обнаружения обновлений.
 */
import { execSync } from "node:child_process";
import { defineConfig, type Plugin } from "vite";
import { VitePWA } from "vite-plugin-pwa";

/** 16 МБ на файл в precache — с запасом под dev- и release-сборки `stratio_wasm_bg.wasm`. */
const MAX_PRECACHE_FILE_BYTES = 16 * 1024 * 1024;

/** Вычисляет уникальный идентификатор сборки (короткий git-хэш + метка времени). */
function computeBuildId(): string {
  const fromEnv = process.env.GITHUB_SHA?.trim().slice(0, 10);
  let gitSha = fromEnv || "";
  if (!gitSha) {
    try {
      gitSha = execSync("git rev-parse --short=10 HEAD", { stdio: ["ignore", "pipe", "ignore"] })
        .toString("utf8")
        .trim();
    } catch {
      gitSha = "local";
    }
  }
  return `${gitSha}-${Date.now().toString(36)}`;
}

/** Эмитит `dist/version.json` (не попадает в precache SW) для сверки актуальности клиента. */
function emitVersionJsonPlugin(buildId: string): Plugin {
  return {
    name: "stratio-version-json",
    apply: "build",
    generateBundle() {
      this.emitFile({
        type: "asset",
        fileName: "version.json",
        source: `${JSON.stringify({ buildId })}\n`,
      });
    },
  };
}

const BUILD_ID = computeBuildId();

export default defineConfig({
  define: {
    __STRATIO_BUILD_ID__: JSON.stringify(BUILD_ID),
  },
  plugins: [
    emitVersionJsonPlugin(BUILD_ID),
    VitePWA({
      strategies: "injectManifest",
      srcDir: "src",
      filename: "sw.ts",
      registerType: "autoUpdate",
      // Регистрируем SW вручную в `client/src/pwa.ts`, чтобы управлять моментом перезагрузки
      // (в лобби сразу, во время матча — после выхода) и реакцией на `ProtocolMismatch`.
      injectRegister: false,
      // Иконки из `public/icons/` уже попадают в precache через `globPatterns` (без дублей).
      includeManifestIcons: false,
      manifest: {
        id: "/",
        name: "Stratio",
        short_name: "Stratio",
        description: "Мультиплеерная гексагональная стратегия в реальном времени",
        lang: "ru",
        start_url: "/",
        scope: "/",
        display: "fullscreen",
        display_override: ["fullscreen", "standalone"],
        orientation: "any",
        background_color: "#121316",
        theme_color: "#121316",
        icons: [
          {
            src: "/icons/icon-192.png",
            sizes: "192x192",
            type: "image/png",
            purpose: "any",
          },
          {
            src: "/icons/icon-512.png",
            sizes: "512x512",
            type: "image/png",
            purpose: "any",
          },
          {
            src: "/icons/icon-512-maskable.png",
            sizes: "512x512",
            type: "image/png",
            purpose: "maskable",
          },
        ],
      },
      injectManifest: {
        // Включаем `.wasm` в precache для мгновенного старта клиента из локального кэша
        // (`manifest.webmanifest` добавляется `vite-plugin-pwa` автоматически).
        globPatterns: ["**/*.{js,css,html,wasm,svg,png}"],
        // `version.json` обязан всегда идти в сеть, чтобы ловить обновления в обход кэша.
        globIgnores: ["**/version.json"],
        maximumFileSizeToCacheInBytes: MAX_PRECACHE_FILE_BYTES,
      },
    }),
  ],
});
