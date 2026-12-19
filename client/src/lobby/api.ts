/**
 * HTTP-клиент к мета-серверу `stratio-meta` (аккаунты, сессии, матчмейкинг и лидерборды).
 * Опирается на docs/network_and_meta.md §4–§5 и маршруты `crates/stratio-meta/src/`.
 * Все запросы отправляются с `credentials: "include"`, чтобы браузер передавал HttpOnly cookie `stratio_session`.
 */

/** Локальные dev-хосты Vite, с которых мета-сервер по умолчанию доступен на порту 8080. */
const LOCAL_DEV_HOSTS = new Set(["127.0.0.1:5173", "localhost:5173"]);
const DEFAULT_LOCAL_META_URL = "http://127.0.0.1:8080";

/** Данные аккаунта, возвращаемые при успешной регистрации или входе. */
export interface AuthUser {
  id: number;
  username: string;
}

/** Итог одного завершённого матча в списке `recent_matches` профиля. */
export interface RecentMatch {
  id: number;
  score: number;
  survival_sec: number;
  kills: number;
  buildings_destroyed: number;
  ended_at: number;
}

/** Полный профиль авторизованного игрока из `GET /api/auth/me`. */
export interface AccountProfile {
  id: number;
  username: string;
  games_played: number;
  total_score: number;
  best_score: number;
  total_kills: number;
  best_survival_sec: number;
  last_seen_at: number | null;
  recent_matches: RecentMatch[];
}

/** Ответ `POST /api/join` с адресом WebSocket игровой ноды и подписанным `join_token`. */
export interface JoinResponse {
  ws_url: string;
  join_token: string;
}

/** Допустимые метрики сортировки для `GET /api/leaderboards`. */
export type LeaderboardMetric = "best_score" | "total_kills" | "best_survival";

/** Допустимые периоды расчёта для `GET /api/leaderboards`. */
export type LeaderboardPeriod = "all" | "week" | "day";

/** Одна строка глобального рейтинга в ответе `GET /api/leaderboards`. */
export interface LeaderboardEntry {
  rank: number;
  account_id: number;
  username: string;
  value: number;
  games_played: number;
}

/** Полный ответ `GET /api/leaderboards`. */
export interface LeaderboardResponse {
  metric: LeaderboardMetric;
  period: LeaderboardPeriod;
  entries: LeaderboardEntry[];
}

/**
 * Ошибка HTTP-запроса к `stratio-meta`.
 * Хранит HTTP-статус и человекочитаемое сообщение (обычно из JSON-поля `error`).
 */
export class MetaApiError extends Error {
  readonly status: number;

  constructor(status: number, message: string) {
    super(message);
    this.name = "MetaApiError";
    this.status = status;
  }
}

/**
 * Вычисляет базовый URL мета-сервера:
 * 1) если в URL страницы передан `?meta=...`, берём его (обрезая завершающие `/`);
 * 2) в локальном dev (`127.0.0.1:5173` или `localhost:5173`) — `http://127.0.0.1:8080`;
 * 3) в продакшене — `""` (тот же origin за обратным прокси Nginx).
 */
export function resolveMetaBaseUrl(): string {
  const params = new URLSearchParams(window.location.search);
  const override = params.get("meta")?.trim();
  if (override) {
    return override.replace(/\/+$/, "");
  }

  if (LOCAL_DEV_HOSTS.has(window.location.host)) {
    return DEFAULT_LOCAL_META_URL;
  }

  return "";
}

/**
 * `GET /api/auth/me` — проверяет текущую cookie-сессию.
 * Возвращает профиль с `recent_matches` или `null`, если сессия отсутствует/истекла (`401`).
 */
export async function getMe(): Promise<AccountProfile | null> {
  const res = await fetch(`${resolveMetaBaseUrl()}/api/auth/me`, {
    method: "GET",
    credentials: "include",
  });

  if (res.status === 401) {
    return null;
  }

  return parseJsonOrThrow<AccountProfile>(res);
}

/** `POST /api/auth/register` — регистрирует аккаунт по `username` + `password` и ставит cookie-сессию. */
export async function register(username: string, password: string): Promise<AuthUser> {
  return postJson<AuthUser>("/api/auth/register", { username, password });
}

/** `POST /api/auth/login` — проверяет пароль и устанавливает cookie-сессию. */
export async function login(username: string, password: string): Promise<AuthUser> {
  return postJson<AuthUser>("/api/auth/login", { username, password });
}

/** `POST /api/auth/logout` — удаляет текущую сессию на сервере и сбрасывает cookie. */
export async function logout(): Promise<void> {
  const res = await fetch(`${resolveMetaBaseUrl()}/api/auth/logout`, {
    method: "POST",
    credentials: "include",
  });

  if (!res.ok) {
    throw await buildApiError(res);
  }
}

/**
 * `POST /api/join` — запрашивает одноразовый `join_token` и `ws_url` игровой ноды.
 * Авторизованному игроку сервер подставляет `username` из сессии, гостю — переданный `nickname`.
 */
export async function joinGame(nickname?: string): Promise<JoinResponse> {
  const trimmed = nickname?.trim();
  const body = trimmed ? { nickname: trimmed } : {};
  return postJson<JoinResponse>("/api/join", body);
}

/** `GET /api/leaderboards` — загружает Топ-50 игроков по выбранной метрике и периоду. */
export async function getLeaderboards(
  metric: LeaderboardMetric,
  period: LeaderboardPeriod,
): Promise<LeaderboardResponse> {
  const query = new URLSearchParams({ metric, period });
  const res = await fetch(`${resolveMetaBaseUrl()}/api/leaderboards?${query.toString()}`, {
    method: "GET",
    credentials: "include",
  });

  return parseJsonOrThrow<LeaderboardResponse>(res);
}

/** Отправляет POST-запрос с JSON-телом и `credentials: "include"`, разбирает JSON-ответ. */
async function postJson<T>(path: string, body: unknown): Promise<T> {
  const res = await fetch(`${resolveMetaBaseUrl()}${path}`, {
    method: "POST",
    credentials: "include",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(body),
  });

  return parseJsonOrThrow<T>(res);
}

/** Проверяет HTTP-статус и парсит JSON, иначе бросает `MetaApiError` с текстом ошибки сервера. */
async function parseJsonOrThrow<T>(res: Response): Promise<T> {
  if (!res.ok) {
    throw await buildApiError(res);
  }
  return (await res.json()) as T;
}

/** Извлекает `{ error }` из тела ответа сервера или формирует запасное сообщение по HTTP-статусу. */
async function buildApiError(res: Response): Promise<MetaApiError> {
  try {
    const data = (await res.json()) as { error?: unknown };
    if (typeof data.error === "string" && data.error.trim().length > 0) {
      return new MetaApiError(res.status, data.error);
    }
  } catch {
    // Сервер мог вернуть пустое тело или не-JSON (например, 502 от прокси).
  }
  return new MetaApiError(res.status, `Ошибка сервера (${res.status})`);
}
