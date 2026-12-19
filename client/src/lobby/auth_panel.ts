/**
 * Панель гостевого входа, авторизации (Вход/Регистрация) и базового профиля для лобби Stratio.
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
} from "./api";

type AuthTab = "login" | "register";
const GUEST_NICK_KEY = "stratio_guest_nick";

/** Колбэки наружу для запуска матча по `join_token` и реакции на смену сессии. */
export interface AuthPanelCallbacks {
  onJoin: (join: JoinResponse) => void;
  onAuthChange?: (profile: AccountProfile | null) => void;
}

/** Управление смонтированной панелью лобби. */
export interface AuthPanelHandle {
  refresh: () => Promise<void>;
  destroy: () => void;
}

/** Монтирует панель авторизации в `container` и сразу проверяет cookie-сессию через `getMe()`. */
export function mountAuthPanel(
  container: HTMLElement,
  callbacks: AuthPanelCallbacks,
): AuthPanelHandle {
  let tab: AuthTab = "login";
  let profile: AccountProfile | null = null;
  let busy = false;
  let errorText = "";

  const root = el("div", "lobby-card");
  const titleEl = el("h1", "lobby-title", "STRATIO");
  const errorEl = el("div", "lobby-error hidden");
  errorEl.setAttribute("role", "alert");

  // --- Секция гостя и формы Вход / Регистрация ---
  const guestView = el("div", "lobby-stack");
  const guestForm = el("form", "lobby-stack");
  const guestInput = inputEl("text", "Ник для гостевой игры", "nickname", 24);
  guestInput.value = readGuestNick();
  const guestBtn = btnEl("Играть гостем", "lobby-btn lobby-btn-primary", "submit");
  guestForm.append(guestInput, guestBtn);

  const divider = el("div", "lobby-divider");
  divider.append(el("span", "", "или аккаунт"));

  const tabsRow = el("div", "lobby-tabs");
  const loginTabBtn = btnEl("Вход", "lobby-tab is-active", "button");
  const registerTabBtn = btnEl("Регистрация", "lobby-tab", "button");
  tabsRow.append(loginTabBtn, registerTabBtn);

  const authForm = el("form", "lobby-stack");
  const userInput = inputEl("text", "Логин (2–24 символа)", "username", 24);
  const passInput = inputEl("password", "Пароль (от 6 символов)", "current-password");
  const authSubmitBtn = btnEl("Войти", "lobby-btn lobby-btn-secondary", "submit");
  authForm.append(userInput, passInput, authSubmitBtn);

  guestView.append(guestForm, divider, tabsRow, authForm);

  // --- Секция авторизованного игрока (статистика и матчи добавятся в B.3.2a-3) ---
  const profileView = el("div", "lobby-stack hidden");
  const profileNameEl = el("div", "lobby-profile-name");
  const playBtn = btnEl("Играть", "lobby-btn lobby-btn-primary", "button");
  const logoutBtn = btnEl("Выйти", "lobby-btn lobby-btn-ghost", "button");
  profileView.append(profileNameEl, playBtn, logoutBtn);

  root.append(titleEl, errorEl, guestView, profileView);
  container.append(root);

  const render = (): void => {
    const isAuthed = profile !== null;
    guestView.classList.toggle("hidden", isAuthed);
    profileView.classList.toggle("hidden", !isAuthed);
    errorEl.textContent = errorText;
    errorEl.classList.toggle("hidden", errorText.length === 0);

    for (const c of [guestInput, guestBtn, loginTabBtn, registerTabBtn, userInput, passInput, authSubmitBtn, playBtn, logoutBtn]) {
      c.disabled = busy;
    }

    loginTabBtn.classList.toggle("is-active", tab === "login");
    registerTabBtn.classList.toggle("is-active", tab === "register");
    passInput.setAttribute("autocomplete", tab === "login" ? "current-password" : "new-password");
    authSubmitBtn.textContent = tab === "login" ? "Войти" : "Создать аккаунт";
    profileNameEl.textContent = profile ? `Игрок: ${profile.username}` : "";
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

  const loadSession = (): Promise<void> => run(async () => {
    profile = await getMe();
    callbacks.onAuthChange?.(profile);
  });

  loginTabBtn.addEventListener("click", () => { tab = "login"; errorText = ""; render(); });
  registerTabBtn.addEventListener("click", () => { tab = "register"; errorText = ""; render(); });

  guestForm.addEventListener("submit", (e) => {
    e.preventDefault();
    const nick = guestInput.value.trim();
    saveGuestNick(nick);
    void run(async () => callbacks.onJoin(await joinGame(nick)));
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
      callbacks.onAuthChange?.(profile);
    });
  });

  playBtn.addEventListener("click", () => void run(async () => callbacks.onJoin(await joinGame())));
  logoutBtn.addEventListener("click", () => void run(async () => {
    await logout();
    profile = null;
    callbacks.onAuthChange?.(null);
  }));

  void loadSession();
  return { refresh: loadSession, destroy: () => root.remove() };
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

function readGuestNick(): string {
  try { return window.localStorage.getItem(GUEST_NICK_KEY) ?? ""; } catch { return ""; }
}

function saveGuestNick(nick: string): void {
  try {
    if (nick) window.localStorage.setItem(GUEST_NICK_KEY, nick);
    else window.localStorage.removeItem(GUEST_NICK_KEY);
  } catch { /* В приватном режиме storage может быть недоступен. */ }
}
