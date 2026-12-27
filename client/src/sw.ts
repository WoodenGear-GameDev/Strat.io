/**
 * Service Worker PWA Stratio (`vite-plugin-pwa`, режим `injectManifest`).
 * Обеспечивает мгновенный запуск приложения из локального Workbox precache (включая `.wasm`)
 * и быструю активацию новых версий при любом изменении клиента, не кэшируя API, WS и `version.json`.
 */
import { clientsClaim } from "workbox-core";
import {
  cleanupOutdatedCaches,
  createHandlerBoundToURL,
  precacheAndRoute,
  type PrecacheEntry,
} from "workbox-precaching";
import { NavigationRoute, registerRoute } from "workbox-routing";
import { NetworkOnly } from "workbox-strategies";

/** Минимальный контракт глобального контекста SW без конфликта DOM/WebWorker в общем `tsconfig.json`. */
interface ServiceWorkerScopeLite {
  readonly __WB_MANIFEST: Array<PrecacheEntry | string>;
  skipWaiting: () => Promise<void>;
  addEventListener: (type: "install", listener: () => void) => void;
}

const sw = self as unknown as ServiceWorkerScopeLite;

/** Пути, которые всегда идут напрямую в сеть и никогда не подменяются `index.html`. */
const NETWORK_ONLY_DENYLIST = [/^\/api\//, /^\/ws/, /^\/health/, /^\/version\.json$/];

cleanupOutdatedCaches();
// Workbox `injectManifest` ищет в собранном бандле точный литерал `self.__WB_MANIFEST`.
precacheAndRoute((self as unknown as ServiceWorkerScopeLite).__WB_MANIFEST);

// API мета-сервера, WebSocket игровой ноды, healthcheck и `version.json` всегда читаем из сети.
registerRoute(
  ({ url }) => NETWORK_ONLY_DENYLIST.some((pattern) => pattern.test(url.pathname)),
  new NetworkOnly(),
);

// SPA-навигация мгновенно отдаёт закэшированный `index.html` из precache.
registerRoute(
  new NavigationRoute(createHandlerBoundToURL("/index.html"), {
    denylist: NETWORK_ONLY_DENYLIST,
  }),
);

// Сразу активируем новую версию SW после скачивания обновлённых файлов precache.
sw.addEventListener("install", () => {
  void sw.skipWaiting();
});
clientsClaim();
