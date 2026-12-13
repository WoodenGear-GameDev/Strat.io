/**
 * Единая палитра 8 цветов игроков (совпадает с `color_id` на сервере).
 * Используется в `stage.ts`, `drones.ts` и `minimap.ts` без дублирования массивов.
 */

export const PLAYER_COLORS: ReadonlyArray<number> = [
  0x38bdf8, // 0: голубой
  0xf87171, // 1: красный
  0x4ade80, // 2: зелёный
  0xfbbf24, // 3: жёлтый
  0xc084fc, // 4: фиолетовый
  0xfb923c, // 5: оранжевый
  0x2dd4bf, // 6: бирюзовый
  0xf472b6, // 7: розовый
];

export function playerColorHex(colorId: number): number {
  return PLAYER_COLORS[colorId % PLAYER_COLORS.length] ?? PLAYER_COLORS[0];
}

export function playerColorCss(colorId: number): string {
  return `#${playerColorHex(colorId).toString(16).padStart(6, "0")}`;
}
