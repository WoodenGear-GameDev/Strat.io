/**
 * Верхняя левая полоса статов, кнопка быстрого апа Ядра и складная панель `DBG`.
 * Опирается на docs/client_and_controls.md §2 и docs/roadmap.md (Этап B.1).
 */
import type { HudBridge, HudState, HudStatsState } from "./bridge";

/** Целевой интервал троттлинга DOM-обновлений статов (мс). */
const STATS_THROTTLE_MS = 150;

/** Ссылки на изменяемые DOM-узлы верхней полосы и панели отладки. */
interface StatsElements {
  readonly energyRow: HTMLElement;
  readonly energyValue: HTMLElement;
  readonly energyIncome: HTMLElement;
  readonly overcapBadge: HTMLElement;
  readonly essenceValue: HTMLElement;
  readonly scoreValue: HTMLElement;
  readonly supplyValue: HTMLElement;
  readonly hqButton: HTMLButtonElement;
  readonly hqLevelValue: HTMLElement;
  readonly dbgToggleButton: HTMLButtonElement;
  readonly dbgPanel: HTMLElement;
  readonly fpsValue: HTMLElement;
  readonly tpsValue: HTMLElement;
  readonly pingValue: HTMLElement;
  readonly cmdAckValue: HTMLElement;
  readonly tickValue: HTMLElement;
  readonly entitiesValue: HTMLElement;
}

/** Кэш предыдущих значений, чтобы менять DOM строго при фактическом изменении (`prev !== next`). */
interface StatsRenderCache {
  energyText: string;
  incomeText: string;
  isOvercap: boolean | null;
  essenceText: string;
  scoreText: string;
  supplyText: string;
  hqLevelText: string;
  hqTitle: string;
  canUpgradeHq: boolean | null;
  fpsText: string;
  tpsText: string;
  pingText: string;
  cmdAckText: string;
  tickText: string;
  entitiesText: string;
}

/**
 * Монтирует верхнюю полосу статов и складную панель `DBG` в контейнер `.hud`.
 * Возвращает функцию очистки (отписка от моста, сброс таймера и удаление DOM).
 */
export function mountStatsHud(hudRoot: HTMLElement, bridge: HudBridge): () => void {
  const { stackEl, els } = createStatsDom();
  hudRoot.appendChild(stackEl);

  const cache = createEmptyCache();
  let dbgOpen = false;
  let lastRenderMs = -STATS_THROTTLE_MS;
  let pendingState: HudState | null = null;
  let throttleTimerId: number | null = null;

  const applyRender = (state: HudState): void => {
    lastRenderMs = performance.now();
    renderStats(els, cache, state.stats);
  };

  const handleHqClick = (): void => {
    bridge.dispatch({ type: "upgrade_hq" });
  };

  const handleDbgToggle = (): void => {
    dbgOpen = !dbgOpen;
    els.dbgToggleButton.classList.toggle("active", dbgOpen);
    els.dbgToggleButton.setAttribute("aria-pressed", String(dbgOpen));
    els.dbgPanel.classList.toggle("hidden", !dbgOpen);
  };

  els.hqButton.addEventListener("click", handleHqClick);
  els.dbgToggleButton.addEventListener("click", handleDbgToggle);

  const unsubscribe = bridge.subscribe((state) => {
    const elapsed = performance.now() - lastRenderMs;
    if (elapsed >= STATS_THROTTLE_MS && throttleTimerId === null) {
      applyRender(state);
      return;
    }

    // Сохраняем самый свежий снимок, чтобы не потерять его в конце окна троттлинга.
    pendingState = state;
    if (throttleTimerId === null) {
      const delay = Math.max(0, STATS_THROTTLE_MS - elapsed);
      throttleTimerId = window.setTimeout(() => {
        throttleTimerId = null;
        if (pendingState !== null) {
          const next = pendingState;
          pendingState = null;
          applyRender(next);
        }
      }, delay);
    }
  });

  return () => {
    unsubscribe();
    if (throttleTimerId !== null) {
      window.clearTimeout(throttleTimerId);
      throttleTimerId = null;
    }
    els.hqButton.removeEventListener("click", handleHqClick);
    els.dbgToggleButton.removeEventListener("click", handleDbgToggle);
    stackEl.remove();
  };
}

/** Применяет новые значения статов и метрик `DBG`, обновляя только изменившиеся узлы. */
function renderStats(els: StatsElements, cache: StatsRenderCache, stats: HudStatsState): void {
  const energyText = `${Math.floor(stats.energy)} / ${Math.floor(stats.energyCap)}`;
  if (cache.energyText !== energyText) {
    cache.energyText = energyText;
    els.energyValue.textContent = energyText;
  }

  const incomeSign = stats.energyIncome >= 0 ? "+" : "";
  const incomeText = `${incomeSign}${Math.round(stats.energyIncome)}/с`;
  if (cache.incomeText !== incomeText) {
    cache.incomeText = incomeText;
    els.energyIncome.textContent = incomeText;
  }

  if (cache.isOvercap !== stats.isOvercap) {
    cache.isOvercap = stats.isOvercap;
    els.energyRow.classList.toggle("is-overcap", stats.isOvercap);
    els.overcapBadge.classList.toggle("hidden", !stats.isOvercap);
  }

  const essenceText = String(Math.floor(stats.essence));
  if (cache.essenceText !== essenceText) {
    cache.essenceText = essenceText;
    els.essenceValue.textContent = essenceText;
  }

  const scoreText = String(Math.floor(stats.score));
  if (cache.scoreText !== scoreText) {
    cache.scoreText = scoreText;
    els.scoreValue.textContent = scoreText;
  }

  const supplyText = `${stats.supplyUsed} / ${stats.supplyCap}`;
  if (cache.supplyText !== supplyText) {
    cache.supplyText = supplyText;
    els.supplyValue.textContent = supplyText;
  }

  const hqLevelText = String(stats.hqLevel);
  if (cache.hqLevelText !== hqLevelText) {
    cache.hqLevelText = hqLevelText;
    els.hqLevelValue.textContent = hqLevelText;
  }

  const hqTitle =
    stats.hqUpgradeCost !== null
      ? `Ядро ур. ${stats.hqLevel} — улучшить за ${stats.hqUpgradeCost} Энергии`
      : `Ядро ур. ${stats.hqLevel} (максимум)`;
  if (cache.hqTitle !== hqTitle) {
    cache.hqTitle = hqTitle;
    els.hqButton.title = hqTitle;
  }

  if (cache.canUpgradeHq !== stats.canUpgradeHq) {
    cache.canUpgradeHq = stats.canUpgradeHq;
    els.hqButton.classList.toggle("hq-ready", stats.canUpgradeHq);
  }

  const fpsText = String(Math.round(stats.dbg.fps));
  if (cache.fpsText !== fpsText) {
    cache.fpsText = fpsText;
    els.fpsValue.textContent = fpsText;
  }

  const tpsText = String(Math.round(stats.dbg.tps));
  if (cache.tpsText !== tpsText) {
    cache.tpsText = tpsText;
    els.tpsValue.textContent = tpsText;
  }

  const pingText = String(Math.round(stats.dbg.pingMs));
  if (cache.pingText !== pingText) {
    cache.pingText = pingText;
    els.pingValue.textContent = pingText;
  }

  const cmdAckText = String(Math.round(stats.dbg.cmdAckMs));
  if (cache.cmdAckText !== cmdAckText) {
    cache.cmdAckText = cmdAckText;
    els.cmdAckValue.textContent = cmdAckText;
  }

  const tickText = String(stats.dbg.tick);
  if (cache.tickText !== tickText) {
    cache.tickText = tickText;
    els.tickValue.textContent = tickText;
  }

  const entitiesText = String(stats.dbg.entitiesCount);
  if (cache.entitiesText !== entitiesText) {
    cache.entitiesText = entitiesText;
    els.entitiesValue.textContent = entitiesText;
  }
}

/** Создаёт пустой кэш строк и флагов для первичного сравнения. */
function createEmptyCache(): StatsRenderCache {
  return {
    energyText: "",
    incomeText: "",
    isOvercap: null,
    essenceText: "",
    scoreText: "",
    supplyText: "",
    hqLevelText: "",
    hqTitle: "",
    canUpgradeHq: null,
    fpsText: "",
    tpsText: "",
    pingText: "",
    cmdAckText: "",
    tickText: "",
    entitiesText: "",
  };
}

/** Собирает статическую разметку верхней полосы статов и панели `DBG` 1 раз при монтировании. */
function createStatsDom(): { stackEl: HTMLElement; els: StatsElements } {
  const stackEl = document.createElement("div");
  stackEl.className = "hud-top-left-stack";

  // Статическая разметка без динамических данных: дальше обновляются только textContent/classList.
  stackEl.innerHTML = `
    <div class="hud-top-left panel hud-strip">
      <div class="strip-item strip-energy" data-ref="energy-row" title="Энергия / лимит и доход">
        <svg class="strip-ico" viewBox="0 0 24 24" aria-hidden="true">
          <path d="M13 2L4.5 13.5H11L10 22l9.5-11.5H13L13 2z" fill="currentColor" />
        </svg>
        <strong data-ref="energy">0 / 0</strong>
        <span class="strip-rate" data-ref="income">+0/с</span>
        <span class="overcap-badge hidden" data-ref="overcap">ОВЕРКАП</span>
      </div>
      <div class="strip-item trophy-chip" title="Эссенция (в Ядре)">
        <svg class="strip-ico" viewBox="0 0 24 24" aria-hidden="true">
          <polygon points="12,3 20,12 12,21 4,12" fill="none" stroke="currentColor" stroke-width="2" />
        </svg>
        <strong data-ref="essence">0</strong>
      </div>
      <div class="strip-item strip-score" title="Очки матча">
        <svg class="strip-ico" viewBox="0 0 24 24" aria-hidden="true">
          <path d="M12 3l2.6 5.3 5.9.9-4.2 4.1 1 5.8-5.3-2.8-5.3 2.8 1-5.8-4.2-4.1 5.9-.9L12 3z" fill="none" stroke="currentColor" stroke-width="2" stroke-linejoin="round" />
        </svg>
        <strong data-ref="score">0</strong>
      </div>
      <div class="strip-item strip-army" title="Дроны / Лимит">
        <svg class="strip-ico" viewBox="0 0 24 24" aria-hidden="true">
          <polygon points="12,4 20,19 12,15 4,19" fill="currentColor" />
        </svg>
        <strong data-ref="supply">0 / 0</strong>
      </div>
      <button type="button" class="strip-hq-btn hq-lvl-btn" data-ref="hq-btn" title="Ядро (клик — улучшить)">
        <svg class="strip-ico" viewBox="0 0 24 24" aria-hidden="true">
          <polygon points="12,3 20,7.5 20,16.5 12,21 4,16.5 4,7.5" fill="currentColor" />
        </svg>
        <span>Ядро <strong data-ref="hq-level">1</strong></span>
      </button>
    </div>

    <button type="button" class="pill-toggle" data-ref="dbg-toggle" title="Отладка" aria-pressed="false">
      <span class="pill-dot"></span>
      <span>DBG</span>
    </button>

    <div class="panel debug-panel hidden" data-ref="dbg-panel">
      <div class="debug-grid">
        <span class="dbg-item">FPS <strong data-ref="fps">0</strong></span>
        <span class="dbg-item">TPS <strong data-ref="tps">0</strong></span>
        <span class="dbg-item">Ping <strong data-ref="ping">0</strong> мс</span>
        <span class="dbg-item">Отклик <strong data-ref="cmd-ack">0</strong> мс</span>
        <span class="dbg-item">Тик <strong data-ref="tick">0</strong></span>
        <span class="dbg-item">Сущн. <strong data-ref="entities">0</strong></span>
      </div>
    </div>
  `;

  return {
    stackEl,
    els: {
      energyRow: requireRef<HTMLElement>(stackEl, "energy-row"),
      energyValue: requireRef<HTMLElement>(stackEl, "energy"),
      energyIncome: requireRef<HTMLElement>(stackEl, "income"),
      overcapBadge: requireRef<HTMLElement>(stackEl, "overcap"),
      essenceValue: requireRef<HTMLElement>(stackEl, "essence"),
      scoreValue: requireRef<HTMLElement>(stackEl, "score"),
      supplyValue: requireRef<HTMLElement>(stackEl, "supply"),
      hqButton: requireRef<HTMLButtonElement>(stackEl, "hq-btn"),
      hqLevelValue: requireRef<HTMLElement>(stackEl, "hq-level"),
      dbgToggleButton: requireRef<HTMLButtonElement>(stackEl, "dbg-toggle"),
      dbgPanel: requireRef<HTMLElement>(stackEl, "dbg-panel"),
      fpsValue: requireRef<HTMLElement>(stackEl, "fps"),
      tpsValue: requireRef<HTMLElement>(stackEl, "tps"),
      pingValue: requireRef<HTMLElement>(stackEl, "ping"),
      cmdAckValue: requireRef<HTMLElement>(stackEl, "cmd-ack"),
      tickValue: requireRef<HTMLElement>(stackEl, "tick"),
      entitiesValue: requireRef<HTMLElement>(stackEl, "entities"),
    },
  };
}

/** Находит обязательный узел внутри созданного фрагмента по `data-ref`. */
function requireRef<T extends HTMLElement>(root: HTMLElement, ref: string): T {
  const el = root.querySelector<T>(`[data-ref="${ref}"]`);
  if (el === null) {
    throw new Error(`HUD stats: не найден элемент data-ref="${ref}"`);
  }
  return el;
}
