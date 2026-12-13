/**
 * Инициализация сцены PixiJS v8: арена (3 кольца + круг обзора), Ядро, подсветка гекса
 * и привязка событий камеры `База` (зум колесом к курсору, пан, возврат по `Space`).
 * Опирается на docs/client_and_controls.md §1, §3–§4 и docs/roadmap.md (Этап A.2).
 */
import { type Application, Container, Graphics } from "pixi.js";
import type { ArenaConfig, ClientApp } from "../wasm-pkg/stratio_wasm";

/**
 * Строит мировой контейнер `world`, рисует кольца, Ядро и контур подсветки гекса,
 * затем связывает события браузера с камерой `ClientApp` в Rust.
 */
export function mountStage(app: Application, engine: ClientApp): void {
  const world = new Container();
  const unitVertices = engine.unit_hex_vertices();

  // Читаем статические параметры арены 1 раз при старте и сразу освобождаем временный WASM-объект.
  const arena = engine.arena_config();
  try {
    const rings = new Graphics();
    drawRings(rings, arena);
    world.addChild(rings);

    // Открытая строительная сетка базы (7 гексов вокруг Ядра Lv1) под Ядром и подсветкой.
    const openGrid = new Graphics();
    drawOpenHexes(openGrid, unitVertices, engine.open_hex_centers(), arena.hex_size);
    world.addChild(openGrid);

    const hqHex = new Graphics();
    drawScaledPoly(hqHex, unitVertices, arena.hex_size, 0x1a2639, 0x4cc9f0, 1);
    world.addChild(hqHex);

    const hoverHex = new Graphics();
    drawScaledPoly(hoverHex, unitVertices, arena.hex_size, 0x4cc9f0, 0x90e0ef, 0.14);
    hoverHex.visible = false;

    // Вкладываем 3 фиксированных ромба внутрь `hoverHex`: они двигаются вместе с ним,
    // а в `updateHover` мы просто включаем видимость того сектора (0, 1 или 2), который выбрал Rust.
    const hoverRhombuses: Graphics[] = [];
    for (let sector = 0; sector < 3; sector += 1) {
      const rhombus = new Graphics();
      const rhombusVerts = engine.unit_rhombus_vertices(sector);
      drawScaledPoly(rhombus, rhombusVerts, arena.hex_size, 0x38bdf8, 0xe0f2fe, 0.35);
      rhombus.visible = false;
      hoverHex.addChild(rhombus);
      hoverRhombuses.push(rhombus);
    }
    world.addChild(hoverHex);

    app.stage.addChild(world);
    applyCamera(world, engine);

    bindStageEvents(app, world, hoverHex, hoverRhombuses, engine);
  } finally {
    arena.free();
  }
}

/** Подключает ресайз, зум колесом, единый `PointerEvent` (пан + 2-пальцевый пинч), hover и `Space`. */
function bindStageEvents(
  app: Application,
  world: Container,
  hoverHex: Graphics,
  hoverRhombuses: Graphics[],
  engine: ClientApp,
): void {
  // Переводит координаты события браузера в CSS-пиксели относительно левого верхнего угла канваса.
  const toCanvasPoint = (event: MouseEvent): [number, number] => {
    const rect = app.canvas.getBoundingClientRect();
    return [event.clientX - rect.left, event.clientY - rect.top];
  };

  // При изменении размера окна сообщаем новые размеры в камеру Rust и обновляем `world`.
  app.renderer.on("resize", () => {
    engine.resize(app.screen.width, app.screen.height);
    applyCamera(world, engine);
  });

  // Зум колесом мыши строго к точке под курсором (`passive: false` нужен для `preventDefault()`).
  app.canvas.addEventListener(
    "wheel",
    (event) => {
      event.preventDefault();
      const [sx, sy] = toCanvasPoint(event);
      const factor = event.deltaY < 0 ? 1.12 : 1 / 1.12;

      engine.zoom_at(sx, sy, factor);
      applyCamera(world, engine);
    },
    { passive: false },
  );

  // Отключаем контекстное меню браузера по ПКМ, чтобы правая кнопка работала для пана.
  app.canvas.addEventListener("contextmenu", (event) => {
    event.preventDefault();
  });

  // Единый `PointerEvent`: TS не классифицирует устройства и не парсит жесты — всё уходит в Rust.
  app.canvas.addEventListener("pointerdown", (event) => {
    const [sx, sy] = toCanvasPoint(event);
    app.canvas.setPointerCapture(event.pointerId);
    engine.pointer_down(event.pointerId, sx, sy, event.pointerType);
  });

  app.canvas.addEventListener("pointermove", (event) => {
    const [sx, sy] = toCanvasPoint(event);
    const cameraChanged = engine.pointer_move(event.pointerId, sx, sy);
    if (cameraChanged) {
      applyCamera(world, engine);
    }
  });

  app.canvas.addEventListener("pointerup", (event) => {
    engine.pointer_up(event.pointerId);
  });

  app.canvas.addEventListener("pointercancel", (event) => {
    engine.pointer_cancel(event.pointerId);
  });

  app.canvas.addEventListener("pointerleave", () => {
    engine.pointer_leave();
    hoverHex.visible = false;
  });

  // Клавиатура: `WASD`/Стрелки и мгновенные хоткеи (`Space`, `Q`, `~`) обрабатываются строго в Rust.
  window.addEventListener("keydown", (event) => {
    if (engine.key_down(event.code)) {
      event.preventDefault();
      applyCamera(world, engine);
    }
  });

  window.addEventListener("keyup", (event) => {
    engine.key_up(event.code);
  });

  // При переключении окна (Alt+Tab) браузер не шлёт `keyup`, поэтому сбрасываем зажатые клавиши.
  window.addEventListener("blur", () => {
    engine.clear_keys();
  });

  // Покадровый цикл PixiJS (60–144 FPS): шагаем камеру по `WASD` и каждый кадр пересчитываем hover.
  app.ticker.add((ticker) => {
    const dtSec = ticker.deltaMS / 1000;
    if (engine.tick_frame(dtSec)) {
      applyCamera(world, engine);
    }
    updateHover(hoverHex, hoverRhombuses, engine);
  });
}

/** Применяет рассчитанные в Rust сдвиг и масштаб камеры к контейнеру `world`. */
function applyCamera(world: Container, engine: ClientApp): void {
  const view = engine.camera_view();
  try {
    world.position.set(view.offset_x, view.offset_y);
    world.scale.set(view.zoom);
  } finally {
    view.free();
  }
}

/**
 * Спрашивает у Rust ближайший гекс и ромб под последней позицией курсора и двигает `hoverHex`.
 * Если курсор за пределами канваса, `engine.hover_hex()` возвращает `undefined` (из `Option::None`).
 */
function updateHover(
  hoverHex: Graphics,
  hoverRhombuses: Graphics[],
  engine: ClientApp,
): void {
  const snap = engine.hover_hex();
  if (snap === undefined) {
    hoverHex.visible = false;
    return;
  }

  try {
    hoverHex.position.set(snap.center_x, snap.center_y);
    hoverHex.visible = true;
    for (let i = 0; i < hoverRhombuses.length; i += 1) {
      hoverRhombuses[i].visible = i === snap.rhombus;
    }
  } finally {
    snap.free();
  }
}

/**
 * Рисует 3 концентрических контура арены, круг обзора базы (`vision_radius`)
 * и минимальную окружность Вельцля (`welzl_*`) вокруг открытых гексов `open_hexes`.
 */
function drawRings(graphics: Graphics, arena: ArenaConfig): void {
  graphics
    .circle(arena.welzl_x, arena.welzl_y, arena.welzl_radius)
    .stroke({ width: 2, color: 0x22c55e, alpha: 0.45 });

  graphics
    .circle(0, 0, arena.vision_radius)
    .stroke({ width: 2, color: 0x38bdf8, alpha: 0.25 });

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
 * Рисует полупрозрачные контуры всех открытых гексов базы (`open_hexes`).
 * `centers` приходит из Rust плоским массивом `[x0, y0, x1, y1, ...]`.
 */
function drawOpenHexes(
  graphics: Graphics,
  unitVertices: Float32Array,
  centers: Float32Array,
  hexSize: number,
): void {
  for (let c = 0; c < centers.length; c += 2) {
    const cx = centers[c];
    const cy = centers[c + 1];
    const poly: number[] = [];
    for (let i = 0; i < unitVertices.length; i += 2) {
      poly.push(cx + unitVertices[i] * hexSize, cy + unitVertices[i + 1] * hexSize);
    }
    graphics
      .poly(poly)
      .fill({ color: 0x38bdf8, alpha: 0.05 })
      .stroke({ width: 1.5, color: 0x38bdf8, alpha: 0.28 });
  }
}

/**
 * Масштабирует единичные вершины многоугольника (гекса — 12 чисел, ромба — 8 чисел)
 * и рисует заливку с контуром вокруг локального центра `(0, 0)`.
 */
function drawScaledPoly(
  graphics: Graphics,
  unitVertices: Float32Array,
  radius: number,
  fillColor: number,
  strokeColor: number,
  fillAlpha: number,
): void {
  // Умножаем все координаты `[x0, y0, ...]` на `radius` одним циклом (равномерный масштаб от (0, 0)).
  const scaledPoints: number[] = [];
  for (let i = 0; i < unitVertices.length; i += 1) {
    scaledPoints.push(unitVertices[i] * radius);
  }

  graphics
    .poly(scaledPoints)
    .fill({ color: fillColor, alpha: fillAlpha })
    .stroke({ width: 2, color: strokeColor });
}
