/**
 * Единая палитра цветов игроков и колец Аттракторов.
 * Свой игрок всегда использует фиксированную сине-голубую тему (`MY_THEME`),
 * а враги получают одну из 8 гармоничных приглушённых тем по `color_id` с сервера.
 */

const DARK_BASE = 0x0e1013;
const WHITE = 0xffffff;

/** Полная мини-тема одного игрока (4+ тона из базового оттенка для 3-слойного рендера). */
export interface PlayerTheme {
  /** Цвета корпуса 6 типов зданий (`0..5`: Ядро, Генератор, Турель, Казарма, Узел, Движок). */
  readonly bodyColors: ReadonlyArray<number>;
  /** Затемнённый тон для башни Турели, ангара Казармы, внутреннего гекса Узла и брони Титана. */
  readonly dark: number;
  /** Яркий акцент для периметра базы, ника, связей Узлов, щита и деталей модулей. */
  readonly accent: number;
  /** Насыщенный, но спокойный цвет корпуса дронов на тёмном фоне `#121316`. */
  readonly drone: number;
  /** Светлый блик для ядра дронов и деталей. */
  readonly gleam: number;
  /** Нижняя и верхняя точки пульсации центра Ядра. */
  readonly hqPulseLow: number;
  readonly hqPulseHigh: number;
}

/** Фиксированная фирменная тема своего игрока (всегда легко узнаётся мышечной памятью). */
const MY_THEME: PlayerTheme = {
  bodyColors: [0x2fa39a, 0x4a78c2, 0x4a78c2, 0x4a78c2, 0x3f8ca8, 0x4f6d9a],
  dark: 0x284777,
  accent: 0xa8c7fa,
  drone: 0x69b8ff,
  gleam: 0xeef7ff,
  hqPulseLow: 0x3e9ed4,
  hqPulseHigh: 0x9ae2ff,
};

/**
 * 8 базовых цветов врагов с выровненной воспринимаемой яркостью и приглушённой насыщенностью.
 * Специально не содержат сине-голубого (занят своим игроком), чистого золота (Lv2/Lv3)
 * и ярко-зелёного (HP-бар).
 */
const ENEMY_BASE_COLORS: ReadonlyArray<number> = [
  0xd4556b, // 0: малиново-красный
  0xd97c43, // 1: тёплый оранжевый
  0x9b6dd6, // 2: сиренево-фиолетовый
  0xd661a0, // 3: розово-маджентовый
  0x4da87d, // 4: изумрудно-шалфейный
  0xc99a42, // 5: охристо-медный
  0xdc6c58, // 6: терракотово-коралловый
  0x7c72d4, // 7: сливово-лавандовый
];

const ENEMY_THEMES: ReadonlyArray<PlayerTheme> = ENEMY_BASE_COLORS.map(makeEnemyTheme);

/** Цвета PvE-Аттракторов по индексу кольца (`0` / `1` / `2`) для PixiJS и 2D Canvas. */
export const ATTRACTOR_RING_COLORS_HEX: ReadonlyArray<number> = [0x38bdf8, 0xf59e0b, 0xe879f9];
export const ATTRACTOR_RING_COLORS_CSS: ReadonlyArray<string> = ATTRACTOR_RING_COLORS_HEX.map(
  (hex) => `#${hex.toString(16).padStart(6, "0")}`,
);

/** Возвращает цветовую тему игрока: для своего — фиксированная синяя, для врага — по `colorId`. */
export function getPlayerTheme(isMine: boolean, colorId: number): PlayerTheme {
  if (isMine) {
    return MY_THEME;
  }
  const idx = ((colorId % ENEMY_THEMES.length) + ENEMY_THEMES.length) % ENEMY_THEMES.length;
  return ENEMY_THEMES[idx];
}

/** Линейно смешивает два 24-битных RGB-цвета (`t = 0` → `a`, `t = 1` → `b`). */
export function mixHex(a: number, b: number, t: number): number {
  const k = Math.max(0, Math.min(1, t));
  const ar = (a >> 16) & 0xff;
  const ag = (a >> 8) & 0xff;
  const ab = a & 0xff;
  const br = (b >> 16) & 0xff;
  const bg = (b >> 8) & 0xff;
  const bb = b & 0xff;
  const r = Math.round(ar + (br - ar) * k);
  const g = Math.round(ag + (bg - ag) * k);
  const bl = Math.round(ab + (bb - ab) * k);
  return (r << 16) | (g << 8) | bl;
}

/** Строит 4-тоновую тему врага из базового цвета корпуса с лёгким отличием Ядра/Узла/Движка. */
function makeEnemyTheme(base: number): PlayerTheme {
  const hqBody = mixHex(base, WHITE, 0.12);
  const stdBody = mixHex(base, DARK_BASE, 0.06);
  const nodeBody = base;
  const engineBody = mixHex(base, DARK_BASE, 0.22);
  return {
    bodyColors: [hqBody, stdBody, stdBody, stdBody, nodeBody, engineBody],
    dark: mixHex(base, DARK_BASE, 0.36),
    accent: mixHex(base, WHITE, 0.34),
    drone: mixHex(base, WHITE, 0.18),
    gleam: mixHex(base, WHITE, 0.78),
    hqPulseLow: mixHex(base, WHITE, 0.08),
    hqPulseHigh: mixHex(base, WHITE, 0.45),
  };
}
