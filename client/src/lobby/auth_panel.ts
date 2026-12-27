/**
 * Панель лобби Stratio: главное окно (гость / вошедший игрок), модалка Вход/Регистрация и модалка Профиля.
 * Опирается на `client/src/lobby/api.ts` и docs/network_and_meta.md §4–§5.
 * Все пользовательские и серверные строки вставляются строго через `textContent` (без `innerHTML`).
 */

import {
  getMe,
  joinGame,
  login,
  logout,
  MetaApiError,
  register,
  type AccountProfile,
  type JoinResponse,
  type RecentMatch,
} from "./api";
import { hasSavedLocalWorld } from "../storage/local_world";

type AuthTab = "login" | "register";
type ViewMode = "lobby" | "auth" | "profile";
export type AuthShowMode = "lobby" | "auth-login" | "auth-register";

const GUEST_NICK_KEY = "stratio_guest_nick";
const MAX_VISIBLE_MATCHES = 5;

/** Данные успешного входа в матч для передачи в `main.ts` / `ws.ts`. */
export interface AuthJoinPayload {
  join: JoinResponse;
  nickname: string;
  isGuest: boolean;
}

/** Колбэки наружу для запуска матча (онлайн или локально), реакции на сессию и открытия лидерборда. */
export interface AuthPanelCallbacks {
  onJoin: (payload: AuthJoinPayload) => void | Promise<void>;
  onStartLocal?: (payload: { nickname: string; freshWorld: boolean }) => void | Promise<void>;
  onAuthChange?: (profile: AccountProfile | null) => void;
  onOpenLeaderboard?: () => void;
}

/** Управление смонтированной панелью лобби. */
export interface AuthPanelHandle {
  show: (mode?: AuthShowMode) => void;
  hide: () => void;
  refresh: () => Promise<void>;
  destroy: () => void;
}

/** Монтирует панель лобби в `container` и сразу проверяет cookie-сессию через `getMe()`. */
export function mountAuthPanel(
  container: HTMLElement,
  callbacks: AuthPanelCallbacks,
): AuthPanelHandle {
  let view: ViewMode = "lobby";
  let tab: AuthTab = "login";
  let profile: AccountProfile | null = null;
  let hasLocalSave = false;
  let busy = false;
  let errorText = "";

  const root = el("div", "lobby-root");

  // --- 1. Главное окно лобби ---
  const lobbyCard = el("div", "lobby-card");
  const brand = el("div", "lobby-brand");
  const titleEl = el("h1", "lobby-title", "STRATIO");
  brand.append(createBrandEmblem(), titleEl);
  const lobbyErrorEl = el("div", "lobby-error hidden");
  lobbyErrorEl.setAttribute("role", "alert");

  // Плашка авторизованного игрока (скрыта у гостя).
  const accountBar = el("div", "account-bar hidden");
  const accountId = el("div", "account-identity");
  const avatarEl = el("span", "account-avatar");
  const accountNameEl = el("strong", "account-name");
  accountId.append(avatarEl, accountNameEl);

  const accountActions = el("div", "account-actions");
  const openProfileBtn = btnEl("Профиль", "lobby-btn lobby-btn-tonal lobby-btn-sm", "button");
  const logoutBtn = btnEl("Выйти", "lobby-btn lobby-btn-danger lobby-btn-sm", "button");
  accountActions.append(openProfileBtn, logoutBtn);
  accountBar.append(accountId, accountActions);

  // Форма старта матча: у гостя с полем ника, у авторизованного — только кнопка «В бой».
  const playForm = el("form", "lobby-stack");
  const guestInput = inputEl("text", "Введите ник (гость)", "nickname", 24);
  guestInput.value = readGuestNick();
  const playBtn = btnEl("▶ В бой", "lobby-btn lobby-btn-primary", "submit");
  playForm.append(guestInput, playBtn);

  // Локальный оффлайн-мир (хранится в IndexedDB и замораживается при выходе).
  const localRow = el("div", "lobby-row");
  const localPlayBtn = callbacks.onStartLocal
    ? btnEl("Локальная игра", "lobby-btn lobby-btn-tonal", "button")
    : null;
  const localNewBtn = callbacks.onStartLocal
    ? btnEl("Новый мир", "lobby-btn lobby-btn-secondary hidden", "button")
    : null;
  if (localPlayBtn && localNewBtn) {
    localRow.append(localPlayBtn, localNewBtn);
  } else {
    localRow.classList.add("hidden");
  }

  const lobbyRow = el("div", "lobby-row");
  const openAuthBtn = btnEl("Войти / Регистрация", "lobby-btn lobby-btn-secondary", "button");
  lobbyRow.append(openAuthBtn);
  const lbBtn = callbacks.onOpenLeaderboard
    ? btnEl("Лидерборд", "lobby-btn lobby-btn-secondary", "button")
    : null;
  if (lbBtn) lobbyRow.append(lbBtn);

  lobbyCard.append(brand, lobbyErrorEl, accountBar, playForm, localRow, lobbyRow);

  // --- 2. Модалка Вход / Регистрация ---
  const authCard = el("div", "lobby-card hidden");
  const authHeader = el("div", "modal-header");
  const tabsRow = el("div", "lobby-tabs");
  const loginTabBtn = btnEl("Вход", "lobby-tab is-active", "button");
  const registerTabBtn = btnEl("Регистрация", "lobby-tab", "button");
  tabsRow.append(loginTabBtn, registerTabBtn);
  const closeAuthBtn = btnEl("✕", "close-btn", "button");
  closeAuthBtn.title = "Закрыть";
  authHeader.append(tabsRow, closeAuthBtn);

  const authErrorEl = el("div", "lobby-error hidden");
  authErrorEl.setAttribute("role", "alert");

  const authForm = el("form", "lobby-stack");
  const userInput = inputEl("text", "Логин (2–24 символа)", "username", 24);
  const passInput = inputEl("password", "Пароль (от 6 символов)", "current-password");
  const authSubmitBtn = btnEl("Войти", "lobby-btn lobby-btn-primary", "submit");
  authForm.append(userInput, passInput, authSubmitBtn);
  authCard.append(authHeader, authErrorEl, authForm);

  // --- 3. Модалка Профиля (5 плиток + до 5 последних матчей) ---
  const profileCard = el("div", "lobby-card hidden");
  const profileHeader = el("div", "modal-header");
  const profileTitleEl = el("strong", "modal-title");
  const closeProfileBtn = btnEl("✕", "close-btn", "button");
  closeProfileBtn.title = "Закрыть";
  profileHeader.append(profileTitleEl, closeProfileBtn);

  const statsGrid = el("div", "lobby-stats-grid");
  const statTiles = [
    createStatTile("Матчи"),
    createStatTile("Рекорд"),
    createStatTile("Убийства"),
    createStatTile("Выживание"),
    createStatTile("Всего очков"),
  ];
  statsGrid.append(...statTiles.map((s) => s.tile));

  const matchesBox = el("div", "lobby-matches");
  const matchesList = el("div", "lobby-matches-list");
  matchesBox.append(el("div", "lobby-matches-title", `Последние матчи (${MAX_VISIBLE_MATCHES})`), matchesList);
  profileCard.append(profileHeader, statsGrid, matchesBox);

  root.append(lobbyCard, authCard, profileCard);
  container.append(root);

  const render = (): void => {
    const isAuthed = profile !== null;

    lobbyCard.classList.toggle("hidden", view !== "lobby");
    authCard.classList.toggle("hidden", view !== "auth");
    profileCard.classList.toggle("hidden", view !== "profile");

    // В главном лобби у авторизованного скрываем поле гостя и кнопку «Войти / Регистрация».
    accountBar.classList.toggle("hidden", !isAuthed);
    guestInput.classList.toggle("hidden", isAuthed);
    openAuthBtn.classList.toggle("hidden", isAuthed);
    lobbyRow.classList.toggle("hidden", isAuthed && !lbBtn);

    const activeErrorEl = view === "auth" ? authErrorEl : lobbyErrorEl;
    lobbyErrorEl.classList.add("hidden");
    authErrorEl.classList.add("hidden");
    if (errorText) {
      activeErrorEl.textContent = errorText;
      activeErrorEl.classList.remove("hidden");
    }

    const controls = [
      guestInput, playBtn, openAuthBtn, openProfileBtn, logoutBtn,
      loginTabBtn, registerTabBtn, closeAuthBtn, userInput, passInput, authSubmitBtn, closeProfileBtn,
    ];
    if (localPlayBtn) controls.push(localPlayBtn);
    if (localNewBtn) controls.push(localNewBtn);
    if (lbBtn) controls.push(lbBtn);
    for (const c of controls) c.disabled = busy;

    if (localPlayBtn && localNewBtn) {
      localPlayBtn.textContent = hasLocalSave ? "Продолжить локально" : "Локальная игра";
      localNewBtn.classList.toggle("hidden", !hasLocalSave);
    }

    loginTabBtn.classList.toggle("is-active", tab === "login");
    registerTabBtn.classList.toggle("is-active", tab === "register");
    passInput.setAttribute("autocomplete", tab === "login" ? "current-password" : "new-password");
    authSubmitBtn.textContent = tab === "login" ? "Войти" : "Создать аккаунт";

    if (profile) {
      avatarEl.textContent = profile.username.trim().slice(0, 1).toUpperCase() || "?";
      accountNameEl.textContent = profile.username;
      profileTitleEl.textContent = `Профиль · ${profile.username}`;
      const values = [
        String(profile.games_played),
        formatNumber(profile.best_score),
        formatNumber(profile.total_kills),
        formatDuration(profile.best_survival_sec),
        formatNumber(profile.total_score),
      ];
      statTiles.forEach((tile, idx) => { tile.valueEl.textContent = values[idx]; });
      renderRecentMatches(matchesList, profile.recent_matches.slice(0, MAX_VISIBLE_MATCHES));
    }
  };

  const run = async (task: () => Promise<void>): Promise<void> => {
    if (busy) return;
    busy = true;
    errorText = "";
    render();
    try {
      await task();
    } catch (err) {
      errorText = err instanceof MetaApiError
        ? err.message
        : err instanceof Error && err.message ? err.message : "Не удалось связаться с сервером";
    } finally {
      busy = false;
      render();
    }
  };

  const refreshLocalSaveFlag = async (): Promise<void> => {
    hasLocalSave = await hasSavedLocalWorld();
    render();
  };

  const loadSession = async (): Promise<void> => {
    void refreshLocalSaveFlag();
    try {
      profile = await getMe();
      callbacks.onAuthChange?.(profile);
    } catch {
      // В оффлайне `stratio-meta` недоступен — не показываем ошибку при открытии лобби.
      profile = null;
      callbacks.onAuthChange?.(null);
    }
    render();
  };

  const startLocal = (freshWorld: boolean): void => {
    if (!callbacks.onStartLocal) return;
    const nick = profile ? profile.username : guestInput.value.trim();
    if (!profile) saveGuestNick(nick);
    void run(async () => callbacks.onStartLocal?.({
      nickname: nick || "Player",
      freshWorld,
    }));
  };

  localPlayBtn?.addEventListener("click", () => startLocal(false));
  localNewBtn?.addEventListener("click", () => startLocal(true));

  openAuthBtn.addEventListener("click", () => { view = "auth"; errorText = ""; render(); });
  closeAuthBtn.addEventListener("click", () => { view = "lobby"; errorText = ""; render(); });
  openProfileBtn.addEventListener("click", () => { view = "profile"; errorText = ""; render(); });
  closeProfileBtn.addEventListener("click", () => { view = "lobby"; errorText = ""; render(); });
  lbBtn?.addEventListener("click", () => callbacks.onOpenLeaderboard?.());

  loginTabBtn.addEventListener("click", () => { tab = "login"; errorText = ""; render(); });
  registerTabBtn.addEventListener("click", () => { tab = "register"; errorText = ""; render(); });

  playForm.addEventListener("submit", (e) => {
    e.preventDefault();
    if (profile) {
      const current = profile;
      void run(async () => callbacks.onJoin({
        join: await joinGame(),
        nickname: current.username,
        isGuest: false,
      }));
      return;
    }
    const nick = guestInput.value.trim();
    saveGuestNick(nick);
    void run(async () => callbacks.onJoin({
      join: await joinGame(nick),
      nickname: nick || "Guest",
      isGuest: true,
    }));
  });

  authForm.addEventListener("submit", (e) => {
    e.preventDefault();
    const username = userInput.value.trim();
    const password = passInput.value;
    if (!username || !password) {
      errorText = "Введите логин и пароль";
      render();
      return;
    }
    void run(async () => {
      if (tab === "login") await login(username, password);
      else await register(username, password);
      passInput.value = "";
      profile = await getMe();
      view = "lobby";
      callbacks.onAuthChange?.(profile);
    });
  });

  logoutBtn.addEventListener("click", () => void run(async () => {
    await logout();
    profile = null;
    view = "lobby";
    callbacks.onAuthChange?.(null);
  }));

  void loadSession();
  return {
    show: (mode: AuthShowMode = "lobby") => {
      root.classList.remove("hidden");
      errorText = "";
      if (mode === "auth-login") {
        view = "auth";
        tab = "login";
      } else if (mode === "auth-register") {
        view = "auth";
        tab = "register";
      } else {
        view = "lobby";
      }
      render();
    },
    hide: () => root.classList.add("hidden"),
    refresh: loadSession,
    destroy: () => root.remove(),
  };
}

function createBrandEmblem(): SVGSVGElement {
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  svg.setAttribute("viewBox", "0 0 48 48");
  svg.setAttribute("width", "40");
  svg.setAttribute("height", "40");
  svg.setAttribute("fill", "none");
  svg.setAttribute("aria-hidden", "true");
  svg.setAttribute("class", "lobby-emblem");

  const ring = document.createElementNS(ns, "circle");
  ring.setAttribute("cx", "24");
  ring.setAttribute("cy", "24");
  ring.setAttribute("r", "20");
  ring.setAttribute("stroke", "currentColor");
  ring.setAttribute("stroke-width", "2");
  ring.setAttribute("stroke-dasharray", "6 4");
  ring.setAttribute("opacity", "0.55");

  const hex = document.createElementNS(ns, "polygon");
  hex.setAttribute("points", "24,8 37.8,16 37.8,32 24,40 10.2,32 10.2,16");
  hex.setAttribute("fill", "currentColor");
  hex.setAttribute("fill-opacity", "0.16");
  hex.setAttribute("stroke", "currentColor");
  hex.setAttribute("stroke-width", "2.4");
  hex.setAttribute("stroke-linejoin", "round");

  const core = document.createElementNS(ns, "circle");
  core.setAttribute("cx", "24");
  core.setAttribute("cy", "24");
  core.setAttribute("r", "5");
  core.setAttribute("fill", "#ffd166");

  svg.append(ring, hex, core);
  return svg;
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, className: string, text?: string): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

function inputEl(type: "text" | "password", placeholder: string, autocomplete: string, maxLength?: number): HTMLInputElement {
  const input = el("input", "lobby-input");
  input.type = type;
  input.placeholder = placeholder;
  input.setAttribute("autocomplete", autocomplete);
  if (maxLength !== undefined) input.maxLength = maxLength;
  return input;
}

function btnEl(text: string, className: string, type: "button" | "submit"): HTMLButtonElement {
  const btn = el("button", className, text);
  btn.type = type;
  return btn;
}

function createStatTile(label: string): { tile: HTMLDivElement; valueEl: HTMLDivElement } {
  const tile = el("div", "lobby-stat-tile");
  const valueEl = el("div", "lobby-stat-value", "0");
  tile.append(el("div", "lobby-stat-label", label), valueEl);
  return { tile, valueEl };
}

function renderRecentMatches(listEl: HTMLElement, matches: RecentMatch[]): void {
  listEl.replaceChildren();
  if (matches.length === 0) {
    listEl.append(el("div", "lobby-matches-empty", "Сыгранных матчей пока нет"));
    return;
  }
  for (const m of matches) {
    const row = el("div", "lobby-match-row");
    row.append(
      el("span", "lobby-match-score", `${formatNumber(m.score)} очк.`),
      el("span", "lobby-match-meta", `${formatDuration(m.survival_sec)} · ${m.kills} уб. · ${m.buildings_destroyed} зд.`),
      el("span", "lobby-match-date", formatUnixDate(m.ended_at)),
    );
    listEl.append(row);
  }
}

function formatNumber(value: number): string {
  return Math.round(value).toLocaleString("ru-RU");
}

function formatDuration(totalSec: number): string {
  const safe = Math.max(0, Math.floor(totalSec));
  return `${Math.floor(safe / 60)}:${(safe % 60).toString().padStart(2, "0")}`;
}

function formatUnixDate(unixSec: number): string {
  if (!Number.isFinite(unixSec) || unixSec <= 0) return "—";
  return new Date(unixSec * 1000).toLocaleString("ru-RU", { day: "2-digit", month: "2-digit", hour: "2-digit", minute: "2-digit" });
}

function readGuestNick(): string {
  try { return window.localStorage.getItem(GUEST_NICK_KEY) ?? ""; } catch { return ""; }
}

function saveGuestNick(nick: string): void {
  try {
    if (nick) window.localStorage.setItem(GUEST_NICK_KEY, nick);
    else window.localStorage.removeItem(GUEST_NICK_KEY);
  } catch { /* В приватном режиме storage может быть недоступен. */ }
}
