/**
 * Единая палитра цветов игроков (совпадает с `color_id` на сервере) и колец Аттракторов.
 * Используется в `fx.ts` и `minimap.ts` без дублирования массивов.
 */

const PLAYER_COLORS: ReadonlyArray<number> = [
  0x38bdf8, // 0: голубой
  0xf87171, // 1: красный
  0x4ade80, // 2: зелёный
  0xfbbf24, // 3: жёлтый
  0xc084fc, // 4: фиолетовый
  0xfb923c, // 5: оранжевый
  0x2dd4bf, // 6: бирюзовый
  0xf472b6, // 7: розовый
];

/** Цвета PvE-Аттракторов по индексу кольца (`0` / `1` / `2`) для PixiJS. */
export const ATTRACTOR_RING_COLORS_HEX: ReadonlyArray<number> = [0x38bdf8, 0xf59e0b, 0xe879f9];

/** Цвета PvE-Аттракторов по индексу кольца (`0` / `1` / `2`) для 2D Canvas миникарты. */
export const ATTRACTOR_RING_COLORS_CSS: ReadonlyArray<string> = ["#38bdf8", "#f59e0b", "#e879f9"];

export function playerColorCss(colorId: number): string {
  const hex = PLAYER_COLORS[colorId % PLAYER_COLORS.length] ?? PLAYER_COLORS[0];
  return `#${hex.toString(16).padStart(6, "0")}`;
}
