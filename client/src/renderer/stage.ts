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

    const hqHex = new Graphics();
    drawHex(hqHex, unitVertices, arena.hex_size, 0x1a2639, 0x4cc9f0, 1);
    world.addChild(hqHex);

    const hoverHex = new Graphics();
    drawHex(hoverHex, unitVertices, arena.hex_size, 0x4cc9f0, 0x90e0ef, 0.22);
    hoverHex.visible = false;
    world.addChild(hoverHex);

    app.stage.addChild(world);
    applyCamera(world, engine);

    bindStageEvents(app, world, hoverHex, engine);
  } finally {
    arena.free();
  }
}

/** Подключает ресайз, зум колесом к курсору, пан перетаскиванием, hover и возврат по `Space`. */
function bindStageEvents(
  app: Application,
  world: Container,
  hoverHex: Graphics,
  engine: ClientApp,
): void {
  let isPanning = false;
  let lastX = 0;
  let lastY = 0;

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
      const rect = app.canvas.getBoundingClientRect();
      const sx = event.clientX - rect.left;
      const sy = event.clientY - rect.top;
      const factor = event.deltaY < 0 ? 1.12 : 1 / 1.12;

      engine.zoom_at(sx, sy, factor);
      applyCamera(world, engine);
      updateHover(hoverHex, engine, sx, sy);
    },
    { passive: false },
  );

  // Отключаем контекстное меню браузера по ПКМ, чтобы правая кнопка работала для пана.
  app.canvas.addEventListener("contextmenu", (event) => {
    event.preventDefault();
  });

  app.canvas.addEventListener("pointerdown", (event) => {
    isPanning = true;
    lastX = event.clientX;
    lastY = event.clientY;
    app.canvas.setPointerCapture(event.pointerId);
  });

  app.canvas.addEventListener("pointermove", (event) => {
    const rect = app.canvas.getBoundingClientRect();
    const sx = event.clientX - rect.left;
    const sy = event.clientY - rect.top;

    if (isPanning) {
      const dx = event.clientX - lastX;
      const dy = event.clientY - lastY;
      lastX = event.clientX;
      lastY = event.clientY;

      engine.pan_by_screen(dx, dy);
      applyCamera(world, engine);
    }

    updateHover(hoverHex, engine, sx, sy);
  });

  const stopPan = (): void => {
    isPanning = false;
  };
  app.canvas.addEventListener("pointerup", stopPan);
  app.canvas.addEventListener("pointercancel", stopPan);
  app.canvas.addEventListener("pointerleave", () => {
    isPanning = false;
    hoverHex.visible = false;
  });

  // Клавиша `Space` возвращает камеру на Ядро `(0, 0)` (docs/client_and_controls.md §3).
  window.addEventListener("keydown", (event) => {
    if (event.code === "Space") {
      event.preventDefault();
      engine.reset_to_base();
      applyCamera(world, engine);
    }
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

/** Спрашивает у Rust, какой гекс находится под экранной точкой `(screenX, screenY)`, и двигает `hoverHex`. */
function updateHover(
  hoverHex: Graphics,
  engine: ClientApp,
  screenX: number,
  screenY: number,
): void {
  const snap = engine.hover_hex_at(screenX, screenY);
  try {
    hoverHex.position.set(snap.center_x, snap.center_y);
    hoverHex.visible = true;
  } finally {
    snap.free();
  }
}

/**
 * Рисует 3 концентрических контура арены и тонкий круг обзора базы (`vision_radius`),
 * чтобы на экране была видна граница ограничения камеры `allowVisionClamp`.
 */
function drawRings(graphics: Graphics, arena: ArenaConfig): void {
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
 * Масштабирует единичные вершины из WASM и рисует заливку с контуром гекса
 * вокруг его локального центра `(0, 0)`.
 */
function drawHex(
  graphics: Graphics,
  unitVertices: Float32Array,
  radius: number,
  fillColor: number,
  strokeColor: number,
  fillAlpha: number,
): void {
  // Умножаем все 12 чисел `[x0, y0, ...]` на `radius` одним циклом (равномерный масштаб от (0, 0)).
  const scaledPoints: number[] = [];
  for (let i = 0; i < unitVertices.length; i += 1) {
    scaledPoints.push(unitVertices[i] * radius);
  }

  graphics
    .poly(scaledPoints)
    .fill({ color: fillColor, alpha: fillAlpha })
    .stroke({ width: 2, color: strokeColor });
}
