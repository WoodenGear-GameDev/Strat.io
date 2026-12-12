/**
 * Инициализация сцены PixiJS v8 и отрисовка базовой арены (3 кольца + Ядро в центре).
 * Опирается на docs/client_and_controls.md §1 (простой рендер PixiJS v8)
 * и docs/roadmap.md (Этап A.2 — отрисовка Ядра и контуров 3 колец арены).
 */
import { type Application, Container, Graphics } from "pixi.js";
import { type ArenaConfig, snap_to_hex } from "../wasm-pkg/stratio_wasm";

/**
 * Создаёт мировой контейнер `world`, рисует внутри него 3 концентрических кольца арены,
 * Ядро в точке `(0, 0)` и полупрозрачный контур подсветки гекса под курсором (`hoverHex`).
 */
export function mountStage(
  app: Application,
  unitVertices: Float32Array,
  arena: ArenaConfig,
): void {
  // `Container` группирует все объекты игрового мира (как `Transform` + `Stack` в Flutter):
  // когда мы сдвигаем или масштабируем `world`, кольца, Ядро и подсветка двигаются вместе.
  const world = new Container();

  const rings = new Graphics();
  drawRings(rings, arena);
  world.addChild(rings);

  const hqHex = new Graphics();
  drawHex(hqHex, unitVertices, arena.hex_size, 0x1a2639, 0x4cc9f0, 1);
  world.addChild(hqHex);

  // Полупрозрачный контур, который прыгает по центрам гексов вслед за курсором.
  // Пока курсор не зашёл на канвас, держим его скрытым (`visible = false`).
  const hoverHex = new Graphics();
  drawHex(hoverHex, unitVertices, arena.hex_size, 0x4cc9f0, 0x90e0ef, 0.22);
  hoverHex.visible = false;
  world.addChild(hoverHex);

  app.stage.addChild(world);

  centerWorldOnHq(app, world);

  // При изменении размера окна (`resizeTo: window`) удерживаем Ядро в центре экрана.
  app.renderer.on("resize", () => {
    centerWorldOnHq(app, world);
  });

  // Отслеживаем движение мыши/стилуса/пальца и спрашиваем у Rust, над каким гексом курсор.
  app.canvas.addEventListener("pointermove", (event) => {
    const rect = app.canvas.getBoundingClientRect();
    // `world.toLocal(...)` переводит пиксели экрана в мировые координаты контейнера `world`
    // (полный аналог `RenderBox.globalToLocal` в Flutter — сам учитывает сдвиг и масштаб).
    const worldPoint = world.toLocal({
      x: event.clientX - rect.left,
      y: event.clientY - rect.top,
    });

    const snap = snap_to_hex(worldPoint.x, worldPoint.y);
    try {
      hoverHex.position.set(snap.center_x, snap.center_y);
      hoverHex.visible = true;
    } finally {
      snap.free();
    }
  });

  app.canvas.addEventListener("pointerleave", () => {
    hoverHex.visible = false;
  });
}

/**
 * Рисует 3 концентрических контура арены вокруг мирового центра `(0, 0)`:
 * Кольцо 1 (внутреннее), Кольцо 2 (среднее) и границу Кольца 3 (`map_radius`).
 */
function drawRings(graphics: Graphics, arena: ArenaConfig): void {
  // Толщина линий задана в мировых единицах: при сжатии арены радиуса 4500 в экран
  // (~0.08–0.12x) толщина 14..22 даёт аккуратный контур ~1.5–2.5 px на экране.
  graphics
    .circle(0, 0, arena.ring1_radius)
    .stroke({ width: 14, color: 0x38bdf8, alpha: 0.45 });

  graphics
    .circle(0, 0, arena.ring2_radius)
    .stroke({ width: 14, color: 0xf59e0b, alpha: 0.45 });

  graphics
    .circle(0, 0, arena.map_radius)
    .stroke({ width: 22, color: 0xef4444, alpha: 0.75 });
}

/**
 * Масштабирует единичные вершины из WASM и рисует заливку с контуром гекса
 * вокруг его локального центра `(0, 0)`.
 *
 * `unitVertices` — плоский массив из 12 чисел `[x0, y0, x1, y1, ..., x5, y5]`
 * для гекса радиуса `1.0`.
 */
function drawHex(
  graphics: Graphics,
  unitVertices: Float32Array,
  radius: number,
  fillColor: number,
  strokeColor: number,
  fillAlpha: number,
): void {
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
    .fill({ color: fillColor, alpha: fillAlpha })
    .stroke({ width: 2, color: strokeColor });
}

/**
 * Ставит мировой центр `(0, 0)` (Ядро) в середину экрана в масштабе `1.0`,
 * чтобы гексы и их подсветка под курсором были видны в реальном игровом размере.
 * (В микрошаге A.2.4 сюда подключится полноценная камера `База` с зумом и паном.)
 */
function centerWorldOnHq(app: Application, world: Container): void {
  world.position.set(app.screen.width / 2, app.screen.height / 2);
  world.scale.set(1);
}
