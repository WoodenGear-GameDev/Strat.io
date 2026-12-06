// Экраны лобби, авторизации, профиля игрока и глобального лидерборда.
// Все DOM-узлы создаются безопасно через `document.createElement` и `textContent`
// без использования `innerHTML` с пользовательскими данными.

import {
  fetchLeaderboard,
  fetchMe,
  fetchUserProfile,
  getStoredToken,
  joinMatchmaking,
  loginAccount,
  registerAccount,
  setStoredToken,
  type LeaderboardSort,
  type MatchmakingJoinRes,
  type PublicUser,
} from "./api.js";

/** Параметры инициализации мета-экранов. */
export interface MetaUiOptions {
  /** Флаг автономного режима (`?mock=1`), отображает бейдж и подсказку демо-аккаунта. */
  isMock?: boolean;
  /** Коллбэк успешного входа в матч после ответа `joinMatchmaking`. */
  onEnterBattle: (joinRes: MatchmakingJoinRes, displayName: string) => void;
}

/** Интерфейс управления экранами лобби и модалок. */
export interface MetaUiHandle {
  /** Показывает экран лобби. */
  showLobby: () => void;
  /** Скрывает экран лобби (при переходе в боевой HUD). */
  hideLobby: () => void;
  /** Удаляет все DOM-элементы и глобальные обработчики. */
  dispose: () => void;
}

function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  className?: string,
  text?: string,
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (className) {
    node.className = className;
  }
  if (text !== undefined) {
    node.textContent = text;
  }
  return node;
}

function formatDuration(totalSec: number): string {
  const sec = Math.max(0, Math.floor(totalSec));
  const m = Math.floor(sec / 60);
  const s = sec % 60;
  return `${m}:${String(s).padStart(2, "0")}`;
}

function createBrandEmblem(): HTMLElement {
  const ns = "http://www.w3.org/2000/svg";
  const wrap = el("div", "meta-brand-emblem");
  wrap.setAttribute("aria-hidden", "true");

  const svg = document.createElementNS(ns, "svg");
  svg.setAttribute("viewBox", "0 0 48 48");
  svg.setAttribute("width", "38");
  svg.setAttribute("height", "38");
  svg.setAttribute("fill", "none");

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
  core.setAttribute("fill", "#e8c584");

  svg.append(ring, hex, core);
  wrap.append(svg);
  return wrap;
}

function createLobbyIcon(kind: "play" | "user" | "trophy"): SVGSVGElement {
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("width", "18");
  svg.setAttribute("height", "18");
  svg.setAttribute("fill", "none");
  svg.setAttribute("aria-hidden", "true");

  if (kind === "play") {
    const path = document.createElementNS(ns, "path");
    path.setAttribute(
      "d",
      "M8 5.14v13.72a1 1 0 0 0 1.52.85l11.1-6.86a1 1 0 0 0 0-1.7L9.52 4.29A1 1 0 0 0 8 5.14z",
    );
    path.setAttribute("fill", "currentColor");
    svg.append(path);
  } else if (kind === "user") {
    const head = document.createElementNS(ns, "circle");
    head.setAttribute("cx", "12");
    head.setAttribute("cy", "8");
    head.setAttribute("r", "4");
    head.setAttribute("stroke", "currentColor");
    head.setAttribute("stroke-width", "2");
    const body = document.createElementNS(ns, "path");
    body.setAttribute("d", "M4.5 20a7.5 7.5 0 0 1 15 0");
    body.setAttribute("stroke", "currentColor");
    body.setAttribute("stroke-width", "2");
    body.setAttribute("stroke-linecap", "round");
    svg.append(head, body);
  } else {
    const cup = document.createElementNS(ns, "path");
    cup.setAttribute("d", "M7 4h10v5a5 5 0 0 1-10 0V4z");
    cup.setAttribute("stroke", "currentColor");
    cup.setAttribute("stroke-width", "2");
    cup.setAttribute("stroke-linejoin", "round");
    const handles = document.createElementNS(ns, "path");
    handles.setAttribute("d", "M7 6H4v2a3 3 0 0 0 3 3M17 6h3v2a3 3 0 0 1-3 3M12 14v5M8 19h8");
    handles.setAttribute("stroke", "currentColor");
    handles.setAttribute("stroke-width", "2");
    handles.setAttribute("stroke-linecap", "round");
    svg.append(cup, handles);
  }
  return svg;
}

function createStatTile(label: string, value: string): HTMLElement {
  const tile = el("div", "meta-stat-tile");
  tile.append(el("span", "hud-stat-label", label), el("strong", "meta-stat-value", value));
  return tile;
}

/** Монтирует лобби и модальные окна аккаунта/профиля/лидерборда в корневой контейнер. */
export function mountMetaUi(root: HTMLElement, options: MetaUiOptions): MetaUiHandle {
  const { isMock = false, onEnterBattle } = options;

  let currentUser: PublicUser | null = null;
  let authMode: "login" | "register" = "login";
  let currentLbSort: LeaderboardSort = "best_score";
  let isJoining = false;

  const container = el("div", "stratio-meta");

  // -------------------------------------------------------------------------
  // 1. Экран лобби
  // -------------------------------------------------------------------------
  const lobbyBackdrop = el("div", "hud-modal-backdrop meta-lobby-backdrop");
  const lobbyCard = el("div", "hud-panel meta-lobby-card");

  const brandWrap = el("div", "meta-brand");
  const brandTitleRow = el("div", "meta-brand-row");
  const brandTitle = el("h1");
  brandTitle.append("STRAT", el("span", "meta-brand-dot", "."), "IO");
  brandTitleRow.append(brandTitle);
  if (isMock) {
    brandTitleRow.append(el("span", "hud-badge hud-badge--mock", "Mock"));
  }
  brandWrap.append(
    createBrandEmblem(),
    brandTitleRow,
    el("p", "meta-subtitle", "Орбитальная стратегия в реальном времени"),
  );

  // Плашка авторизованного игрока
  const accountBar = el("div", "meta-account-bar hud-hidden");
  const accountIdentity = el("div", "meta-account-identity");
  const accountAvatar = el("span", "meta-avatar", "S");
  const accountMeta = el("div", "meta-account-meta");
  accountMeta.append(el("span", "hud-stat-label", "Командир"));
  const accountUsername = el("strong", "meta-account-name", "");
  accountMeta.append(accountUsername);
  accountIdentity.append(accountAvatar, accountMeta);

  const accountActions = el("div", "meta-account-actions");
  const openProfileBtn = el("button", "hud-btn", "Профиль");
  openProfileBtn.type = "button";
  const logoutBtn = el("button", "hud-btn hud-btn--danger", "Выйти");
  logoutBtn.type = "button";
  accountActions.append(openProfileBtn, logoutBtn);
  accountBar.append(accountIdentity, accountActions);

  // Поле гостевого ника
  const guestWrap = el("div", "meta-field-wrap");
  const guestInput = el("input", "meta-input");
  guestInput.type = "text";
  guestInput.maxLength = 24;
  guestInput.placeholder = "Введите ник (гость)";
  guestInput.autocomplete = "off";
  guestWrap.append(guestInput);

  // Главная кнопка «В бой»
  const playBtn = el("button", "hud-btn hud-btn--primary meta-play-btn");
  playBtn.type = "button";
  playBtn.append(createLobbyIcon("play"), el("span", undefined, "В бой"));

  // Нижний ряд кнопок: Вход/Регистрация и Лидерборд
  const lobbyRow = el("div", "meta-lobby-row");
  const openAuthBtn = el("button", "hud-btn");
  openAuthBtn.type = "button";
  openAuthBtn.append(createLobbyIcon("user"), el("span", undefined, "Войти / Регистрация"));
  const openLbBtn = el("button", "hud-btn");
  openLbBtn.type = "button";
  openLbBtn.append(createLobbyIcon("trophy"), el("span", undefined, "Лидерборд"));
  lobbyRow.append(openAuthBtn, openLbBtn);

  const lobbyStatus = el("div", "meta-status-text", "");

  lobbyCard.append(brandWrap, accountBar, guestWrap, playBtn, lobbyRow, lobbyStatus);
  lobbyBackdrop.append(lobbyCard);

  // -------------------------------------------------------------------------
  // 2. Модалка входа / регистрации
  // -------------------------------------------------------------------------
  const authBackdrop = el("div", "hud-modal-backdrop hud-hidden");
  const authModal = el("div", "hud-panel meta-modal");

  const authHeader = el("div", "meta-modal-header");
  const authTabs = el("div", "meta-tabs meta-segmented-tabs");
  const tabLogin = el("button", "hud-btn hud-btn--active", "Вход");
  tabLogin.type = "button";
  const tabRegister = el("button", "hud-btn", "Регистрация");
  tabRegister.type = "button";
  authTabs.append(tabLogin, tabRegister);

  const authCloseBtn = el("button", "hud-btn meta-close-btn", "✕");
  authCloseBtn.type = "button";
  authCloseBtn.title = "Закрыть";
  authHeader.append(authTabs, authCloseBtn);

  const authEmail = el("input", "meta-input");
  authEmail.type = "email";
  authEmail.placeholder = "Email";
  authEmail.autocomplete = "email";

  const authUsername = el("input", "meta-input hud-hidden");
  authUsername.type = "text";
  authUsername.maxLength = 24;
  authUsername.placeholder = "Никнейм (2–24 символа)";
  authUsername.autocomplete = "username";

  const authPassword = el("input", "meta-input");
  authPassword.type = "password";
  authPassword.placeholder = "Пароль (мин. 6 символов)";
  authPassword.autocomplete = "current-password";

  const authSubmitBtn = el("button", "hud-btn hud-btn--primary meta-submit-btn", "Войти");
  authSubmitBtn.type = "button";

  const authHint = el(
    "div",
    "meta-hint-text",
    isMock ? "Mock-аккаунт: demo@stratio.io / 123456" : "",
  );
  if (!isMock) {
    authHint.classList.add("hud-hidden");
  }

  const authError = el("div", "meta-error-text", "");

  authModal.append(
    authHeader,
    authEmail,
    authUsername,
    authPassword,
    authSubmitBtn,
    authHint,
    authError,
  );
  authBackdrop.append(authModal);

  // -------------------------------------------------------------------------
  // 3. Модалка профиля игрока
  // -------------------------------------------------------------------------
  const profileBackdrop = el("div", "hud-modal-backdrop hud-hidden");
  const profileModal = el("div", "hud-panel meta-modal meta-modal--wide");

  const profileHeader = el("div", "meta-modal-header");
  const profileTitle = el("h3", "meta-modal-title", "Профиль");
  const profileCloseBtn = el("button", "hud-btn meta-close-btn", "✕");
  profileCloseBtn.type = "button";
  profileCloseBtn.title = "Закрыть";
  profileHeader.append(profileTitle, profileCloseBtn);

  const profileContent = el("div", "meta-modal-scroll", "Загрузка...");
  profileModal.append(profileHeader, profileContent);
  profileBackdrop.append(profileModal);

  // -------------------------------------------------------------------------
  // 4. Модалка глобального лидерборда
  // -------------------------------------------------------------------------
  const lbBackdrop = el("div", "hud-modal-backdrop hud-hidden");
  const lbModal = el("div", "hud-panel meta-modal meta-modal--wide");

  const lbHeader = el("div", "meta-modal-header");
  const lbTitle = el("h3", "meta-modal-title", "Глобальный лидерборд");
  const lbCloseBtn = el("button", "hud-btn meta-close-btn", "✕");
  lbCloseBtn.type = "button";
  lbCloseBtn.title = "Закрыть";
  lbHeader.append(lbTitle, lbCloseBtn);

  const lbSortTabs = el("div", "meta-tabs");
  const lbSortButtons = new Map<LeaderboardSort, HTMLButtonElement>();
  const sortDefs: readonly { sort: LeaderboardSort; label: string }[] = [
    { sort: "best_score", label: "Рекорд" },
    { sort: "total_kills", label: "Убийства" },
    { sort: "total_score", label: "Всего очков" },
  ];
  for (const def of sortDefs) {
    const btn = el("button", "hud-btn", def.label);
    btn.type = "button";
    btn.classList.toggle("hud-btn--active", def.sort === currentLbSort);
    btn.addEventListener("click", () => {
      currentLbSort = def.sort;
      for (const [sortKey, b] of lbSortButtons) {
        b.classList.toggle("hud-btn--active", sortKey === currentLbSort);
      }
      void loadGlobalLeaderboard();
    });
    lbSortButtons.set(def.sort, btn);
    lbSortTabs.append(btn);
  }

  const lbContent = el("div", "meta-modal-scroll", "Загрузка...");
  lbModal.append(lbHeader, lbSortTabs, lbContent);
  lbBackdrop.append(lbModal);

  container.append(lobbyBackdrop, authBackdrop, profileBackdrop, lbBackdrop);
  root.append(container);

  // -------------------------------------------------------------------------
  // Логика обновления UI и обработчиков
  // -------------------------------------------------------------------------

  function updateAccountUi(): void {
    if (currentUser) {
      accountBar.classList.remove("hud-hidden");
      accountUsername.textContent = currentUser.username;
      accountAvatar.textContent = (currentUser.username.trim()[0] ?? "S").toUpperCase();
      guestWrap.classList.add("hud-hidden");
      openAuthBtn.classList.add("hud-hidden");
    } else {
      accountBar.classList.add("hud-hidden");
      guestWrap.classList.remove("hud-hidden");
      openAuthBtn.classList.remove("hud-hidden");
    }
  }

  function setAuthMode(mode: "login" | "register"): void {
    authMode = mode;
    tabLogin.classList.toggle("hud-btn--active", mode === "login");
    tabRegister.classList.toggle("hud-btn--active", mode === "register");
    authUsername.classList.toggle("hud-hidden", mode === "login");
    authSubmitBtn.textContent = mode === "login" ? "Войти" : "Создать аккаунт";
    authPassword.autocomplete = mode === "login" ? "current-password" : "new-password";
    authError.textContent = "";
  }

  async function submitAuth(): Promise<void> {
    const email = authEmail.value.trim();
    const username = authUsername.value.trim();
    const password = authPassword.value;

    authError.textContent = "";
    if (!email.includes("@")) {
      authError.textContent = "Введите корректный email";
      return;
    }
    if (authMode === "register" && (username.length < 2 || username.length > 24)) {
      authError.textContent = "Никнейм должен содержать от 2 до 24 символов";
      return;
    }
    if (password.length < 6) {
      authError.textContent = "Пароль должен содержать минимум 6 символов";
      return;
    }

    authSubmitBtn.disabled = true;
    try {
      const res =
        authMode === "login"
          ? await loginAccount(email, password)
          : await registerAccount(email, username, password);
      setStoredToken(res.token);
      currentUser = res.user;
      updateAccountUi();
      authBackdrop.classList.add("hud-hidden");
      lobbyStatus.textContent = "";
    } catch (err) {
      authError.textContent = err instanceof Error ? err.message : "Ошибка авторизации";
    } finally {
      authSubmitBtn.disabled = false;
    }
  }

  async function openProfile(username: string): Promise<void> {
    profileTitle.textContent = `Профиль: ${username}`;
    profileContent.replaceChildren(el("p", "meta-status-text", "Загрузка..."));
    profileBackdrop.classList.remove("hud-hidden");

    try {
      const data = await fetchUserProfile(username);
      const s = data.stats;

      const metricsGrid = el("div", "meta-profile-grid");
      metricsGrid.append(
        createStatTile("Игр сыграно", String(s?.games_played ?? 0)),
        createStatTile("Лучший счёт", String(s?.best_score ?? 0)),
        createStatTile("Всего очков", String(s?.total_score ?? 0)),
        createStatTile("Убийства", String(s?.total_kills ?? 0)),
        createStatTile("Снесено зданий", String(s?.total_buildings_destroyed ?? 0)),
        createStatTile("Время выживания", formatDuration(s?.total_survival_sec ?? 0)),
      );

      const matchesHeading = el("h4", "meta-section-title", "Последние матчи");
      const matches = data.recent_matches.slice(0, 10);

      if (matches.length === 0) {
        profileContent.replaceChildren(
          metricsGrid,
          matchesHeading,
          el("p", "meta-status-text", "Матчей пока нет"),
        );
        return;
      }

      const table = el("table", "meta-table");
      const thead = el("thead");
      const headRow = el("tr");
      for (const col of ["Режим", "Очки", "Убийства", "Здания", "Время"]) {
        headRow.append(el("th", undefined, col));
      }
      thead.append(headRow);

      const tbody = el("tbody");
      for (const match of matches) {
        const tr = el("tr");
        const scoreCell = el("td");
        scoreCell.append(el("strong", undefined, String(match.score)));
        tr.append(
          el("td", undefined, match.mode.toUpperCase()),
          scoreCell,
          el("td", undefined, String(match.kills)),
          el("td", undefined, String(match.buildings_destroyed)),
          el("td", undefined, formatDuration(match.survival_sec)),
        );
        tbody.append(tr);
      }

      table.append(thead, tbody);
      profileContent.replaceChildren(metricsGrid, matchesHeading, table);
    } catch (err) {
      const message = err instanceof Error ? err.message : "Ошибка загрузки профиля";
      profileContent.replaceChildren(el("p", "meta-error-text", message));
    }
  }

  async function loadGlobalLeaderboard(): Promise<void> {
    lbContent.replaceChildren(el("p", "meta-status-text", "Загрузка..."));

    try {
      const rows = await fetchLeaderboard(currentLbSort, 50);
      if (rows.length === 0) {
        lbContent.replaceChildren(el("p", "meta-status-text", "Лидерборд пока пуст"));
        return;
      }

      const table = el("table", "meta-table");
      const thead = el("thead");
      const headRow = el("tr");

      headRow.append(el("th", undefined, "#"), el("th", undefined, "Игрок"));

      const bestTh = el(
        "th",
        currentLbSort === "best_score" ? "meta-col-active" : undefined,
        "Рекорд",
      );
      const totalScoreTh = el(
        "th",
        currentLbSort === "total_score" ? "meta-col-active" : undefined,
        "Всего очков",
      );
      const killsTh = el(
        "th",
        currentLbSort === "total_kills" ? "meta-col-active" : undefined,
        "Убийства",
      );
      const gamesTh = el("th", undefined, "Игр");

      headRow.append(bestTh, totalScoreTh, killsTh, gamesTh);
      thead.append(headRow);

      const tbody = el("tbody");
      rows.forEach((row, index) => {
        const tr = el("tr");

        const rankTd = el("td");
        const rankClass = index < 3 ? `meta-rank-badge meta-rank-${index + 1}` : "meta-rank-badge";
        rankTd.append(el("span", rankClass, String(index + 1)));

        const userTd = el("td");
        const userBtn = el("button", "meta-link-btn", row.username);
        userBtn.type = "button";
        userBtn.addEventListener("click", () => {
          void openProfile(row.username);
        });
        userTd.append(userBtn);

        const bestTd = el(
          "td",
          currentLbSort === "best_score" ? "meta-col-active" : undefined,
          String(row.best_score),
        );
        const totalScoreTd = el(
          "td",
          currentLbSort === "total_score" ? "meta-col-active" : undefined,
          String(row.total_score),
        );
        const killsTd = el(
          "td",
          currentLbSort === "total_kills" ? "meta-col-active" : undefined,
          String(row.total_kills),
        );
        const gamesTd = el("td", undefined, String(row.games_played));

        tr.append(rankTd, userTd, bestTd, totalScoreTd, killsTd, gamesTd);
        tbody.append(tr);
      });

      table.append(thead, tbody);
      lbContent.replaceChildren(table);
    } catch (err) {
      const message = err instanceof Error ? err.message : "Ошибка загрузки лидерборда";
      lbContent.replaceChildren(el("p", "meta-error-text", message));
    }
  }

  async function handlePlayClick(): Promise<void> {
    if (isJoining) {
      return;
    }
    isJoining = true;
    playBtn.disabled = true;
    lobbyStatus.textContent = "Подбор арены...";

    try {
      const token = currentUser ? getStoredToken() : null;
      const guestName = guestInput.value.trim() || "Guest";
      const displayName = currentUser ? currentUser.username : guestName;
      const joinRes = await joinMatchmaking(guestName, "ffa", token);
      lobbyStatus.textContent = "";
      onEnterBattle(joinRes, displayName);
    } catch (err) {
      lobbyStatus.textContent = err instanceof Error ? err.message : "Не удалось войти в матч";
    } finally {
      isJoining = false;
      playBtn.disabled = false;
    }
  }

  function closeTopModal(): void {
    // Профиль может открываться поверх лидерборда, поэтому сначала закрываем его.
    if (!profileBackdrop.classList.contains("hud-hidden")) {
      profileBackdrop.classList.add("hud-hidden");
      return;
    }
    if (!authBackdrop.classList.contains("hud-hidden")) {
      authBackdrop.classList.add("hud-hidden");
      return;
    }
    if (!lbBackdrop.classList.contains("hud-hidden")) {
      lbBackdrop.classList.add("hud-hidden");
    }
  }

  // Привязка событий
  openAuthBtn.addEventListener("click", () => {
    setAuthMode("login");
    authBackdrop.classList.remove("hud-hidden");
    authEmail.focus();
  });
  authCloseBtn.addEventListener("click", () => {
    authBackdrop.classList.add("hud-hidden");
  });
  authBackdrop.addEventListener("click", (e) => {
    if (e.target === authBackdrop) {
      authBackdrop.classList.add("hud-hidden");
    }
  });
  tabLogin.addEventListener("click", () => setAuthMode("login"));
  tabRegister.addEventListener("click", () => setAuthMode("register"));
  authSubmitBtn.addEventListener("click", () => void submitAuth());

  const onAuthKeydown = (e: KeyboardEvent): void => {
    if (e.key === "Enter") {
      void submitAuth();
    }
  };
  authEmail.addEventListener("keydown", onAuthKeydown);
  authUsername.addEventListener("keydown", onAuthKeydown);
  authPassword.addEventListener("keydown", onAuthKeydown);

  logoutBtn.addEventListener("click", () => {
    setStoredToken(null);
    currentUser = null;
    updateAccountUi();
  });

  openProfileBtn.addEventListener("click", () => {
    if (currentUser) {
      void openProfile(currentUser.username);
    }
  });
  profileCloseBtn.addEventListener("click", () => {
    profileBackdrop.classList.add("hud-hidden");
  });
  profileBackdrop.addEventListener("click", (e) => {
    if (e.target === profileBackdrop) {
      profileBackdrop.classList.add("hud-hidden");
    }
  });

  openLbBtn.addEventListener("click", () => {
    lbBackdrop.classList.remove("hud-hidden");
    void loadGlobalLeaderboard();
  });
  lbCloseBtn.addEventListener("click", () => {
    lbBackdrop.classList.add("hud-hidden");
  });
  lbBackdrop.addEventListener("click", (e) => {
    if (e.target === lbBackdrop) {
      lbBackdrop.classList.add("hud-hidden");
    }
  });

  playBtn.addEventListener("click", () => void handlePlayClick());
  guestInput.addEventListener("keydown", (e) => {
    if (e.key === "Enter") {
      void handlePlayClick();
    }
  });

  const onWindowKeydown = (e: KeyboardEvent): void => {
    if (e.key === "Escape") {
      closeTopModal();
    }
  };
  window.addEventListener("keydown", onWindowKeydown);

  // Восстановление сессии при монтировании
  const savedToken = getStoredToken();
  if (savedToken) {
    fetchMe(savedToken)
      .then((res) => {
        currentUser = res.user;
        updateAccountUi();
      })
      .catch(() => {
        setStoredToken(null);
        updateAccountUi();
      });
  } else {
    updateAccountUi();
  }

  return {
    showLobby: () => {
      lobbyBackdrop.classList.remove("hud-hidden");
    },
    hideLobby: () => {
      lobbyBackdrop.classList.add("hud-hidden");
      authBackdrop.classList.add("hud-hidden");
      profileBackdrop.classList.add("hud-hidden");
      lbBackdrop.classList.add("hud-hidden");
    },
    dispose: () => {
      window.removeEventListener("keydown", onWindowKeydown);
      container.remove();
    },
  };
}
