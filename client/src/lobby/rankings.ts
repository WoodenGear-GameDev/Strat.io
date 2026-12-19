/**
 * Модальный виджет глобальных лидербордов (`GET /api/leaderboards`) для лобби Stratio.
 * Опирается на `client/src/lobby/api.ts` и docs/network_and_meta.md §4.
 * Все имена и значения выводятся строго через `textContent` (без `innerHTML`).
 */

import {
  getLeaderboards,
  MetaApiError,
  type LeaderboardEntry,
  type LeaderboardMetric,
  type LeaderboardPeriod,
} from "./api";

const METRIC_OPTIONS: ReadonlyArray<{ id: LeaderboardMetric; label: string }> = [
  { id: "best_score", label: "Рекорд" },
  { id: "total_kills", label: "Убийства" },
  { id: "best_survival", label: "Выживание" },
];

const PERIOD_OPTIONS: ReadonlyArray<{ id: LeaderboardPeriod; label: string }> = [
  { id: "all", label: "Всё время" },
  { id: "week", label: "Неделя" },
  { id: "day", label: "День" },
];

/** Колбэки виджета лидерборда. */
export interface RankingsCallbacks {
  onClose?: () => void;
}

/** Управление смонтированным виджетом лидерборда. */
export interface RankingsHandle {
  reload: () => Promise<void>;
  show: () => void;
  hide: () => void;
  destroy: () => void;
}

/** Монтирует модальную карточку глобальных лидербордов в `container` (изначально скрыта). */
export function mountRankings(
  container: HTMLElement,
  callbacks: RankingsCallbacks = {},
): RankingsHandle {
  let metric: LeaderboardMetric = "best_score";
  let period: LeaderboardPeriod = "all";
  let requestSeq = 0;

  const card = el("div", "lobby-card hidden");

  const header = el("div", "modal-header");
  header.append(el("strong", "modal-title", "Глобальный лидерборд"));
  const closeBtn = btnEl("✕", "close-btn");
  closeBtn.title = "Закрыть";
  header.append(closeBtn);

  const metricRow = el("div", "lobby-chips");
  const metricBtns = METRIC_OPTIONS.map((opt) => {
    const btn = btnEl(opt.label, "lobby-chip");
    btn.addEventListener("click", () => {
      if (metric === opt.id) return;
      metric = opt.id;
      syncChips();
      void reload();
    });
    metricRow.append(btn);
    return { id: opt.id, btn };
  });

  const periodRow = el("div", "lobby-chips");
  const periodBtns = PERIOD_OPTIONS.map((opt) => {
    const btn = btnEl(opt.label, "lobby-chip");
    btn.addEventListener("click", () => {
      if (period === opt.id) return;
      period = opt.id;
      syncChips();
      void reload();
    });
    periodRow.append(btn);
    return { id: opt.id, btn };
  });

  const errorEl = el("div", "lobby-error hidden");
  errorEl.setAttribute("role", "alert");

  const listEl = el("div", "lobby-rank-list");
  card.append(header, metricRow, periodRow, errorEl, listEl);
  container.append(card);

  const syncChips = (): void => {
    for (const item of metricBtns) item.btn.classList.toggle("is-active", item.id === metric);
    for (const item of periodBtns) item.btn.classList.toggle("is-active", item.id === period);
  };

  const reload = async (): Promise<void> => {
    const seq = ++requestSeq;
    errorEl.classList.add("hidden");
    listEl.replaceChildren(el("div", "lobby-matches-empty", "Загрузка..."));

    try {
      const data = await getLeaderboards(metric, period);
      if (seq !== requestSeq) return;
      renderEntries(listEl, data.entries, data.metric);
    } catch (err) {
      if (seq !== requestSeq) return;
      listEl.replaceChildren();
      errorEl.textContent = err instanceof MetaApiError
        ? err.message
        : err instanceof Error && err.message ? err.message : "Не удалось загрузить лидерборд";
      errorEl.classList.remove("hidden");
    }
  };

  closeBtn.addEventListener("click", () => {
    card.classList.add("hidden");
    callbacks.onClose?.();
  });

  syncChips();

  return {
    reload,
    show: () => {
      card.classList.remove("hidden");
      void reload();
    },
    hide: () => card.classList.add("hidden"),
    destroy: () => card.remove(),
  };
}

function renderEntries(
  listEl: HTMLElement,
  entries: LeaderboardEntry[],
  metric: LeaderboardMetric,
): void {
  listEl.replaceChildren();
  if (entries.length === 0) {
    listEl.append(el("div", "lobby-matches-empty", "За выбранный период записей пока нет"));
    return;
  }

  for (const entry of entries) {
    const row = el("div", "lobby-rank-row");
    row.append(
      el("span", "lobby-rank-pos", `#${entry.rank}`),
      el("span", "lobby-rank-name", entry.username),
      el("span", "lobby-rank-games", `${entry.games_played} игр`),
      el("span", "lobby-rank-val", formatMetricValue(entry.value, metric)),
    );
    listEl.append(row);
  }
}

function formatMetricValue(value: number, metric: LeaderboardMetric): string {
  if (metric === "best_survival") {
    const safe = Math.max(0, Math.floor(value));
    return `${Math.floor(safe / 60)}:${(safe % 60).toString().padStart(2, "0")}`;
  }
  return Math.round(value).toLocaleString("ru-RU");
}

function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  className: string,
  text?: string,
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

function btnEl(text: string, className: string): HTMLButtonElement {
  const btn = el("button", className, text);
  btn.type = "button";
  return btn;
}
