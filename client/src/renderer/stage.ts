/**
 * Инициализация сцены PixiJS v8 и базовая отрисовка пробного гекса.
 * Опирается на docs/client_and_controls.md §1 (простой рендер PixiJS v8)
 * и docs/roadmap.md (Этап A.1 — базовый гекс в центре экрана).
 */
import { type Application, Graphics } from "pixi.js";

/** Создаёт слой базового гекса, рисует его по вершинам из WASM и держит в центре экрана. */
export function mountStage(app: Application, unitVertices: Float32Array): void {
  const hex = new Graphics();

  // Временный экранный радиус для Этапа A.1 (до появления камеры и world.toml в Этапе A.2).
  const previewRadius = 56;
  drawHex(hex, unitVertices, previewRadius);
  centerHex(app, hex);

  app.stage.addChild(hex);

  // При изменении размера окна (resizeTo: window) пересчитываем центр экрана.
  app.renderer.on("resize", () => {
    centerHex(app, hex);
  });
}

/**
 * Масштабирует единичные вершины из WASM и рисует заливку с контуром гекса
 * вокруг его локального центра `(0, 0)`.
 *
 * `unitVertices` — плоский массив из 12 чисел `[x0, y0, x1, y1, ..., x5, y5]`
 * для гекса радиуса `1.0`.
 */
function drawHex(graphics: Graphics, unitVertices: Float32Array, radius: number): void {
  // Чтобы равномерно увеличить фигуру вокруг `(0, 0)` в `radius` раз (без сплющивания),
  // нужно умножить на `radius` и X, и Y каждой вершины одинаково.
  // Поэтому один цикл проходит по всем 12 числам подряд — на выходе остаётся
  // тот же плоский массив пар `[x0*r, y0*r, x1*r, y1*r, ...]`.
  const scaledPoints: number[] = [];
  for (let i = 0; i < unitVertices.length; i += 1) {
    scaledPoints.push(unitVertices[i] * radius);
  }

  // `graphics.poly(...)` в PixiJS читает плоский массив парами `(x, y)`
  // и сам соединяет 6 вершин отрезками по кругу в замкнутый шестиугольник.
  graphics
    .poly(scaledPoints)
    .fill({ color: 0x1a2639 })
    .stroke({ width: 2, color: 0x4cc9f0 });
}

/**
 * Сдвигает локальный центр `(0, 0)` графического объекта в середину текущего окна.
 * Вынесено отдельно от `drawHex`, чтобы при ресайзе окна не перерисовывать вершины заново.
 */
function centerHex(app: Application, graphics: Graphics): void {
  graphics.position.set(app.screen.width / 2, app.screen.height / 2);
}
