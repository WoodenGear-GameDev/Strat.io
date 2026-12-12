/**
 * Инициализация сцены PixiJS v8 и отрисовка базовой арены (3 кольца + Ядро в центре).
 * Опирается на docs/client_and_controls.md §1 (простой рендер PixiJS v8)
 * и docs/roadmap.md (Этап A.2 — отрисовка Ядра и контуров 3 колец арены).
 */
import { type Application, Container, Graphics } from "pixi.js";
import type { ArenaConfig } from "../wasm-pkg/stratio_wasm";

/**
 * Создаёт мировой контейнер `world`, рисует внутри него 3 концентрических кольца арены
 * и Ядро в точке `(0, 0)`, и подгоняет масштаб под текущее окно.
 */
export function mountStage(
  app: Application,
  unitVertices: Float32Array,
  arena: ArenaConfig,
): void {
  // `Container` группирует все объекты игрового мира (как `Transform` + `Stack` в Flutter):
  // когда мы сдвигаем или масштабируем `world`, кольца и Ядро двигаются вместе как единое целое.
  const world = new Container();

  const rings = new Graphics();
  drawRings(rings, arena);
  world.addChild(rings);

  const hqHex = new Graphics();
  drawHex(hqHex, unitVertices, arena.hex_size);
  world.addChild(hqHex);

  app.stage.addChild(world);

  // Копируем `map_radius` в обычное JS-число прямо сейчас: сразу после выхода из `mountStage`
  // вызывающий код освободит WASM-объект `arena.free()`, поэтому колбэк `resize` не должен
  // обращаться к `arena` позже.
  const mapRadius = arena.map_radius;
  fitArenaToScreen(app, world, mapRadius);

  // При изменении размера окна (`resizeTo: window`) заново центрируем и подгоняем масштаб.
  app.renderer.on("resize", () => {
    fitArenaToScreen(app, world, mapRadius);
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
 * Ставит мировой центр `(0, 0)` в середину экрана и подбирает временный масштаб так,
 * чтобы вся арена диаметром `mapRadius * 2` целиком помещалась в окно с небольшим отступом.
 * (В микрошаге A.2.4 этот временный зум заменится настоящей камерой `База`.)
 */
function fitArenaToScreen(app: Application, world: Container, mapRadius: number): void {
  const minSide = Math.min(app.screen.width, app.screen.height);
  const scale = minSide / (mapRadius * 2.15);

  world.position.set(app.screen.width / 2, app.screen.height / 2);
  world.scale.set(scale);
}
