/**
 * Регистрация PWA Service Worker и фоновый контроль обновлений клиента Stratio.
 * Запуск всегда идёт мгновенно из локального Workbox precache, а проверка свежести
 * (`sw.js` + `/version.json`) выполняется в фоне:
 * - если игрок в лобби — свежая версия применяется сразу через `location.reload()`;
 * - если игрок в матче — обновление откладывается до выхода в лобби / респавна;
 * - если сервер вернул `ProtocolMismatch` — клиент принудительно обновляет SW и перезагружается.
 */
import { registerSW } from "virtual:pwa-register";

const VERSION_URL = "/version.json";
const PERIODIC_CHECK_MS = 5 * 60 * 1000;
const MIN_CHECK_GAP_MS = 15 * 1000;
const PROTOCOL_UPDATE_WAIT_MS = 2500;
const RELOAD_COOLDOWN_MS = 10 * 1000;
const RELOAD_TS_KEY = "stratio_pwa_last_reload_ms";

/** Колбэки интеграции автообновления с жизненным циклом матча. */
export interface PwaUpdaterOptions {
  /** Возвращает `true`, пока игрок находится в активном матче (не выкидываем его перезагрузкой). */
  isInMatch: () => boolean;
}

/** Публичное управление проверкой и применением обновлений PWA. */
export interface PwaUpdaterHandle {
  /** Запускает фоновую проверку `sw.js` и `/version.json` (с защитой от слишком частых вызовов). */
  checkForUpdates: (force?: boolean) => void;
  /** Применяет отложенное обновление при выходе в лобби или перед респавном. Возвращает `true`, если инициирован reload. */
  applyPendingUpdate: () => boolean;
  /** Экстренно обновляет клиент при `ErrorCode::ProtocolMismatch` от сервера. */
  forceUpdateForProtocolMismatch: () => Promise<void>;
}

interface VersionManifest {
  buildId?: unknown;
}

/**
 * Инициализирует Service Worker и фоновую проверку обновлений (только в production-сборке).
 * В `vite dev` возвращает безопасный no-op, чтобы не мешать HMR.
 */
export function initPwaUpdater(options: PwaUpdaterOptions): PwaUpdaterHandle {
  if (!import.meta.env.PROD) {
    return {
      checkForUpdates: () => {},
      applyPendingUpdate: () => false,
      forceUpdateForProtocolMismatch: async () => {},
    };
  }

  let registration: ServiceWorkerRegistration | undefined;
  let pendingReload = false;
  let reloading = false;
  let forceImmediateReload = false;
  let lastCheckMs = 0;

  const hasSw = "serviceWorker" in navigator;
  // Запоминаем до регистрации SW: при самой первой установке (когда контроллера ещё не было)
  // `clientsClaim` вызовет `controllerchange`, но перезагружать только что загруженную страницу не нужно.
  const hadControllerAtBoot = hasSw && Boolean(navigator.serviceWorker.controller);

  const scheduleOrReload = (bypassCooldown: boolean): boolean => {
    if (reloading) return true;
    if (options.isInMatch() && !forceImmediateReload) {
      pendingReload = true;
      return false;
    }
    return triggerReload(bypassCooldown);
  };

  const triggerReload = (bypassCooldown: boolean): boolean => {
    if (reloading) return true;
    if (!bypassCooldown && isReloadOnCooldown()) {
      return false;
    }
    reloading = true;
    pendingReload = false;
    markReloadTimestamp();
    window.location.reload();
    return true;
  };

  const checkVersionJson = async (): Promise<boolean> => {
    try {
      const response = await fetch(VERSION_URL, { cache: "no-cache" });
      if (!response.ok) return false;
      const data = (await response.json()) as VersionManifest;
      return typeof data.buildId === "string" && data.buildId !== __STRATIO_BUILD_ID__;
    } catch {
      return false;
    }
  };

  const runCheck = async (force: boolean): Promise<void> => {
    const now = Date.now();
    if (!force && now - lastCheckMs < MIN_CHECK_GAP_MS) {
      return;
    }
    if (!navigator.onLine) {
      return;
    }
    lastCheckMs = now;

    if (registration) {
      await registration.update().catch(() => {});
    }

    const versionChanged = await checkVersionJson();
    if (!versionChanged) return;

    if (registration) {
      await registration.update().catch(() => {});
      // Если SW по какой-то причине не сменил контроллер (например, инкогнито или первый визит),
      // всё равно планируем обновление после очистки кэшей при выходе из матча.
      if (!hadControllerAtBoot && !options.isInMatch()) {
        await clearAllCaches();
        triggerReload(force);
      }
      return;
    }

    // Браузер/WebView без Service Worker: обновляем страницу напрямую, когда игрок не в матче.
    scheduleOrReload(force);
  };

  if (hasSw) {
    navigator.serviceWorker.addEventListener("controllerchange", () => {
      // Перезагружаем только при реальном обновлении SW (либо при принудительном ProtocolMismatch).
      if (!hadControllerAtBoot && !forceImmediateReload) {
        return;
      }
      scheduleOrReload(forceImmediateReload);
    });

    registerSW({
      immediate: true,
      onRegisteredSW(_swUrl, reg) {
        registration = reg;
        // Сразу проверяем свежесть в фоне (не блокируя мгновенный запуск из precache).
        void runCheck(true);
      },
      onRegisterError(err) {
        console.warn("[stratio-pwa] SW register failed:", err);
      },
    });
  } else {
    void runCheck(true);
  }

  // Повторно проверяем обновления при возврате во вкладку, появлении сети и по таймеру в лобби.
  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState === "visible") {
      void runCheck(false);
    }
  });
  window.addEventListener("online", () => {
    void runCheck(true);
  });
  window.setInterval(() => {
    if (document.visibilityState === "visible" && !options.isInMatch()) {
      void runCheck(false);
    }
  }, PERIODIC_CHECK_MS);

  return {
    checkForUpdates(force = false) {
      void runCheck(force);
    },
    applyPendingUpdate() {
      if (!pendingReload) return false;
      return triggerReload(false);
    },
    async forceUpdateForProtocolMismatch() {
      if (reloading) return;
      forceImmediateReload = true;

      if (registration) {
        await registration.update().catch(() => {});
      }

      // Даём новому SW короткое окно, чтобы докачать бандл и активироваться через `controllerchange`.
      await new Promise<void>((resolve) => window.setTimeout(resolve, PROTOCOL_UPDATE_WAIT_MS));
      if (reloading) return;

      // Фолбэк: сбрасываем Cache Storage и делаем жёсткую перезагрузку, чтобы точно уйти со старого протокола.
      await clearAllCaches();
      triggerReload(true);
    },
  };
}

/** Очищает все кэши Cache Storage перед аварийной перезагрузкой при несовместимом протоколе. */
async function clearAllCaches(): Promise<void> {
  if (!("caches" in window)) return;
  try {
    const keys = await window.caches.keys();
    await Promise.all(keys.map((key) => window.caches.delete(key)));
  } catch {
    // Игнорируем отказ доступа к Cache Storage в приватных режимах.
  }
}

/** Защита от цикла перезагрузок (не чаще одного авто-reload раз в `RELOAD_COOLDOWN_MS`). */
function isReloadOnCooldown(): boolean {
  try {
    const raw = window.sessionStorage.getItem(RELOAD_TS_KEY);
    if (!raw) return false;
    const last = Number(raw);
    return Number.isFinite(last) && Date.now() - last < RELOAD_COOLDOWN_MS;
  } catch {
    return false;
  }
}

function markReloadTimestamp(): void {
  try {
    window.sessionStorage.setItem(RELOAD_TS_KEY, String(Date.now()));
  } catch {
    // В приватном режиме `sessionStorage` может быть недоступен.
  }
}
