// Чистый REST-клиент для взаимодействия с Control Plane `stratio-meta`.
// Все типы строго соответствуют DTO из `crates/stratio-protocol/src/api.rs`
// и обработчикам в `crates/stratio-meta/src/main.rs`.
// В автономном режиме `?mock=1` сетевые запросы не выполняются — используются
// детерминированные локальные моки в памяти.

/** Публичный профиль пользователя без конфиденциальных полей. */
export interface PublicUser {
  id: number;
  username: string;
  selected_skin_id: number;
  created_at: number;
}

/** Агрегированная статистика игрока из таблицы `user_stats`. */
export interface UserStatsRow {
  games_played: number;
  best_score: number;
  total_score: number;
  total_kills: number;
  total_buildings_destroyed: number;
  total_survival_sec: number;
}

/** Запись об одном завершённом матче из таблицы `match_results`. */
export interface MatchResultRow {
  id: number;
  mode: string;
  score: number;
  kills: number;
  buildings_destroyed: number;
  survival_sec: number;
  finished_at: number;
}

/** Ответ успешной регистрации или входа (`POST /api/auth/register`, `POST /api/auth/login`). */
export interface AuthResponse {
  token: string;
  user: PublicUser;
}

/** Полный ответ профиля игрока (`GET /api/auth/me`, `GET /api/users/{username}`). */
export interface ProfileResponse {
  user: PublicUser;
  stats: UserStatsRow | null;
  recent_matches: MatchResultRow[];
}

/** Строка глобального рейтинга (`GET /api/leaderboard`). */
export interface LeaderboardRow {
  username: string;
  selected_skin_id: number;
  games_played: number;
  best_score: number;
  total_score: number;
  total_kills: number;
}

/** Ответ матчмейкинга с адресом игровой ноды и токеном входа (`POST /api/matchmaking/join`). */
export interface MatchmakingJoinRes {
  ws_url: string;
  join_token: string;
}

/** Допустимые поля сортировки глобального лидерборда. */
export type LeaderboardSort = "best_score" | "total_kills" | "total_score";

const TOKEN_STORAGE_KEY = "stratio_token";
const MOCK_TOKEN_PREFIX = "mock-jwt:";

let explicitMockMode: boolean | null = null;

/** Принудительно включает или отключает автономный mock-режим REST-клиента. */
export function setApiMockMode(enabled: boolean): void {
  explicitMockMode = enabled;
}

/** Возвращает `true`, если активен mock-режим (явно или через `?mock=1` в URL). */
export function isApiMockMode(): boolean {
  if (explicitMockMode !== null) {
    return explicitMockMode;
  }
  return new URLSearchParams(window.location.search).get("mock") === "1";
}

/** Читает сохранённый JWT-токен из `localStorage`. */
export function getStoredToken(): string | null {
  try {
    return window.localStorage.getItem(TOKEN_STORAGE_KEY);
  } catch {
    return null;
  }
}

/** Сохраняет или удаляет JWT-токен в `localStorage`. */
export function setStoredToken(token: string | null): void {
  try {
    if (token) {
      window.localStorage.setItem(TOKEN_STORAGE_KEY, token);
    } else {
      window.localStorage.removeItem(TOKEN_STORAGE_KEY);
    }
  } catch {
    // Игнорируем ошибку доступа к localStorage (например, в строгом приватном режиме).
  }
}

function apiBase(): string {
  const raw = import.meta.env.VITE_API_BASE_URL;
  return typeof raw === "string" ? raw.replace(/\/$/, "") : "";
}

function extractErrorMessage(data: unknown, status: number): string {
  if (
    typeof data === "object" &&
    data !== null &&
    "error" in data &&
    typeof data.error === "string" &&
    data.error.length > 0
  ) {
    return data.error;
  }
  return `HTTP ${status}`;
}

async function apiFetch<T>(path: string, init?: RequestInit): Promise<T> {
  const res = await fetch(`${apiBase()}${path}`, init);
  const data: unknown = await res.json().catch(() => ({}));
  if (!res.ok) {
    throw new Error(extractErrorMessage(data, res.status));
  }
  return data as T;
}

// ---------------------------------------------------------------------------
// Локальное хранилище данных для автономного режима `?mock=1`
// ---------------------------------------------------------------------------

interface MockAccountRecord {
  email: string;
  password: string;
  profile: ProfileResponse;
}

const nowSec = Math.floor(Date.now() / 1000);

function makeMockMatches(baseId: number, baseScore: number, count: number): MatchResultRow[] {
  const rows: MatchResultRow[] = [];
  for (let i = 0; i < count; i += 1) {
    rows.push({
      id: baseId + i,
      mode: "ffa",
      score: Math.max(120, Math.round(baseScore - i * 185)),
      kills: Math.max(1, 12 - i),
      buildings_destroyed: Math.max(2, 18 - i * 2),
      survival_sec: 140 + (count - i) * 28,
      finished_at: nowSec - (i + 1) * 3600,
    });
  }
  return rows;
}

const MOCK_ACCOUNTS: MockAccountRecord[] = [
  {
    email: "demo@stratio.io",
    password: "123456",
    profile: {
      user: { id: 1, username: "AstraCore", selected_skin_id: 0, created_at: nowSec - 86400 * 14 },
      stats: {
        games_played: 24,
        best_score: 4820,
        total_score: 41250,
        total_kills: 118,
        total_buildings_destroyed: 304,
        total_survival_sec: 7420,
      },
      recent_matches: makeMockMatches(100, 4820, 10),
    },
  },
  {
    email: "vanguard@stratio.io",
    password: "123456",
    profile: {
      user: { id: 2, username: "Vanguard_04", selected_skin_id: 1, created_at: nowSec - 86400 * 21 },
      stats: {
        games_played: 41,
        best_score: 4390,
        total_score: 68400,
        total_kills: 196,
        total_buildings_destroyed: 512,
        total_survival_sec: 13200,
      },
      recent_matches: makeMockMatches(200, 4390, 8),
    },
  },
  {
    email: "nova@stratio.io",
    password: "123456",
    profile: {
      user: { id: 3, username: "NovaPulse", selected_skin_id: 2, created_at: nowSec - 86400 * 9 },
      stats: {
        games_played: 19,
        best_score: 5140,
        total_score: 33900,
        total_kills: 89,
        total_buildings_destroyed: 215,
        total_survival_sec: 5890,
      },
      recent_matches: makeMockMatches(300, 5140, 6),
    },
  },
  {
    email: "fox@stratio.io",
    password: "123456",
    profile: {
      user: { id: 4, username: "OrbitalFox", selected_skin_id: 0, created_at: nowSec - 86400 * 30 },
      stats: {
        games_played: 58,
        best_score: 3680,
        total_score: 84120,
        total_kills: 164,
        total_buildings_destroyed: 640,
        total_survival_sec: 18400,
      },
      recent_matches: makeMockMatches(400, 3680, 10),
    },
  },
  {
    email: "kestrel@stratio.io",
    password: "123456",
    profile: {
      user: { id: 5, username: "Kestrel", selected_skin_id: 1, created_at: nowSec - 86400 * 5 },
      stats: {
        games_played: 11,
        best_score: 2940,
        total_score: 18600,
        total_kills: 142,
        total_buildings_destroyed: 190,
        total_survival_sec: 3450,
      },
      recent_matches: makeMockMatches(500, 2940, 5),
    },
  },
];

let nextMockUserId = 10;

function cloneProfile(profile: ProfileResponse): ProfileResponse {
  return {
    user: { ...profile.user },
    stats: profile.stats ? { ...profile.stats } : null,
    recent_matches: profile.recent_matches.map((m) => ({ ...m })),
  };
}

function mockRegister(email: string, username: string, password: string): AuthResponse {
  const cleanEmail = email.trim().toLowerCase();
  const cleanUsername = username.trim();
  if (!cleanEmail.includes("@") || cleanEmail.length < 3) {
    throw new Error("Некорректный формат email");
  }
  if (cleanUsername.length < 2 || cleanUsername.length > 24) {
    throw new Error("Никнейм должен быть от 2 до 24 символов");
  }
  if (password.length < 6) {
    throw new Error("Пароль должен содержать минимум 6 символов");
  }
  const duplicate = MOCK_ACCOUNTS.find(
    (acc) =>
      acc.email === cleanEmail ||
      acc.profile.user.username.toLowerCase() === cleanUsername.toLowerCase(),
  );
  if (duplicate) {
    throw new Error("Пользователь с таким email или никнеймом уже существует");
  }

  const user: PublicUser = {
    id: nextMockUserId++,
    username: cleanUsername,
    selected_skin_id: 0,
    created_at: Math.floor(Date.now() / 1000),
  };
  MOCK_ACCOUNTS.push({
    email: cleanEmail,
    password,
    profile: {
      user,
      stats: {
        games_played: 0,
        best_score: 0,
        total_score: 0,
        total_kills: 0,
        total_buildings_destroyed: 0,
        total_survival_sec: 0,
      },
      recent_matches: [],
    },
  });
  return {
    token: `${MOCK_TOKEN_PREFIX}${user.id}`,
    user: { ...user },
  };
}

function mockLogin(email: string, password: string): AuthResponse {
  const cleanEmail = email.trim().toLowerCase();
  if (!cleanEmail.includes("@")) {
    throw new Error("Некорректный формат email");
  }
  const found = MOCK_ACCOUNTS.find((acc) => acc.email === cleanEmail);
  if (!found || found.password !== password) {
    throw new Error("Неверный email или пароль");
  }
  return {
    token: `${MOCK_TOKEN_PREFIX}${found.profile.user.id}`,
    user: { ...found.profile.user },
  };
}

function mockFetchMe(token: string): ProfileResponse {
  if (!token.startsWith(MOCK_TOKEN_PREFIX)) {
    throw new Error("Недействительный токен");
  }
  const id = Number(token.slice(MOCK_TOKEN_PREFIX.length));
  const found = MOCK_ACCOUNTS.find((acc) => acc.profile.user.id === id);
  if (!found) {
    throw new Error("Пользователь не найден");
  }
  return cloneProfile(found.profile);
}

function mockFetchUserProfile(username: string): ProfileResponse {
  const target = username.trim();
  const found = MOCK_ACCOUNTS.find((acc) => acc.profile.user.username === target);
  if (!found) {
    throw new Error("Игрок не найден");
  }
  return cloneProfile(found.profile);
}

function mockFetchLeaderboard(sort: LeaderboardSort, limit: number): LeaderboardRow[] {
  const clampedLimit = Math.max(1, Math.min(100, Math.floor(limit)));
  const rows: LeaderboardRow[] = MOCK_ACCOUNTS.filter((acc) => acc.profile.stats !== null).map(
    (acc) => {
      const s = acc.profile.stats!;
      return {
        username: acc.profile.user.username,
        selected_skin_id: acc.profile.user.selected_skin_id,
        games_played: s.games_played,
        best_score: s.best_score,
        total_score: s.total_score,
        total_kills: s.total_kills,
      };
    },
  );

  rows.sort((a, b) => {
    const primary = b[sort] - a[sort];
    if (primary !== 0) {
      return primary;
    }
    return b.best_score - a.best_score;
  });

  return rows.slice(0, clampedLimit);
}

// ---------------------------------------------------------------------------
// Публичные методы REST-клиента
// ---------------------------------------------------------------------------

/** Регистрирует новый аккаунт игрока (`POST /api/auth/register`). */
export async function registerAccount(
  email: string,
  username: string,
  password: string,
): Promise<AuthResponse> {
  if (isApiMockMode()) {
    return mockRegister(email, username, password);
  }
  return apiFetch<AuthResponse>("/api/auth/register", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ email, username, password }),
  });
}

/** Выполняет вход в существующий аккаунт (`POST /api/auth/login`). */
export async function loginAccount(email: string, password: string): Promise<AuthResponse> {
  if (isApiMockMode()) {
    return mockLogin(email, password);
  }
  return apiFetch<AuthResponse>("/api/auth/login", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ email, password }),
  });
}

/** Загружает профиль текущего авторизованного игрока (`GET /api/auth/me`). */
export async function fetchMe(token: string): Promise<ProfileResponse> {
  if (isApiMockMode()) {
    return mockFetchMe(token);
  }
  return apiFetch<ProfileResponse>("/api/auth/me", {
    headers: { Authorization: `Bearer ${token}` },
  });
}

/** Загружает публичный профиль игрока по никнейму (`GET /api/users/{username}`). */
export async function fetchUserProfile(username: string): Promise<ProfileResponse> {
  if (isApiMockMode()) {
    return mockFetchUserProfile(username);
  }
  return apiFetch<ProfileResponse>(`/api/users/${encodeURIComponent(username)}`);
}

/** Загружает глобальный лидерборд (`GET /api/leaderboard`). */
export async function fetchLeaderboard(
  sort: LeaderboardSort = "best_score",
  limit = 50,
): Promise<LeaderboardRow[]> {
  if (isApiMockMode()) {
    return mockFetchLeaderboard(sort, limit);
  }
  const params = new URLSearchParams({
    sort,
    limit: String(limit),
  });
  return apiFetch<LeaderboardRow[]>(`/api/leaderboard?${params.toString()}`);
}

/** Запрашивает подбор игровой ноды и подписанный `join_token` (`POST /api/matchmaking/join`). */
export async function joinMatchmaking(
  nickname?: string,
  mode = "ffa",
  token?: string | null,
): Promise<MatchmakingJoinRes> {
  if (isApiMockMode()) {
    return {
      ws_url: "ws://mock.local/ws/node-1",
      join_token: "mock-join-token",
    };
  }

  const headers: Record<string, string> = {
    "Content-Type": "application/json",
  };
  if (token) {
    headers["Authorization"] = `Bearer ${token}`;
  }

  const cleanNick = nickname?.trim();
  return apiFetch<MatchmakingJoinRes>("/api/matchmaking/join", {
    method: "POST",
    headers,
    body: JSON.stringify({
      nickname: cleanNick && cleanNick.length > 0 ? cleanNick : null,
      mode,
    }),
  });
}
