/**
 * Инициализация сцены PixiJS v8: арена (3 кольца + круг обзора), Ядро, подсветка гекса
 * и привязка событий камеры `База` (зум колесом к курсору, пан, возврат по `Space`).
 * Опирается на docs/client_and_controls.md §1, §3–§4 и docs/roadmap.md (Этап A.2).
 */
import { type Application, Container, Graphics } from "pixi.js";
import type { ArenaConfig, ClientApp } from "../wasm-pkg/stratio_wasm";
import { drawDrones, drawSquadArcAndReticle } from "./drones";
import { FogOverlay } from "./fog";
import { FxState } from "./fx";

/** Палитра 8 цветов игроков для обводки чужих баз (совпадает с `drones.ts`). */
const PLAYER_COLORS: ReadonlyArray<number> = [
  0x38bdf8, 0xf87171, 0x4ade80, 0xfbbf24, 0xc084fc, 0xfb923c, 0x2dd4bf, 0xf472b6,
];

/** Цвета заливки и обводки для 6 видов модулей базы (индексы совпадают с `BuildingView.kind`). */
const BUILDING_COLORS: ReadonlyArray<{ fill: number; stroke: number }> = [
  { fill: 0x1a2639, stroke: 0x4cc9f0 }, // 0: Ядро
  { fill: 0x164e63, stroke: 0x38bdf8 }, // 1: Генератор (ромб)
  { fill: 0x451a03, stroke: 0xf59e0b }, // 2: Турель
  { fill: 0x14532d, stroke: 0x22c55e }, // 3: Казарма
  { fill: 0x3b0764, stroke: 0xc084fc }, // 4: Узел
  { fill: 0x450a0a, stroke: 0xf87171 }, // 5: Движок
];

/** Цвета подсветки превью стройки: зелёный (можно строить) и красный (запрещено). */
const PREVIEW_VALID_COLOR = 0x22c55e;
const PREVIEW_INVALID_COLOR = 0xef4444;

/** Внешний интерфейс сцены для сетевого транспорта (`ws.ts`). */
export interface StageHandle {
  applyCamera(): void;
  redrawBase(): void;
  setOnOutgoing(callback: () => void): void;
}

/**
 * Строит мировой контейнер `world`, рисует кольца, открытую сетку, модули базы и подсветку слота,
 * затем связывает события браузера с `ClientApp` в Rust.
 */
export function mountStage(app: Application, engine: ClientApp): StageHandle {
  const world = new Container();
  const topWorld = new Container();
  const unitVertices = engine.unit_hex_vertices();
  const unitRhombuses = [0, 1, 2].map((sector) => engine.unit_rhombus_vertices(sector));
  let onOutgoing: () => void = () => {};

  // Читаем статические параметры арены 1 раз при старте и сразу освобождаем временный WASM-объект.
  const arena = engine.arena_config();
  const hexSize = arena.hex_size;
  const openGrid = new Graphics();
  const welzlRing = new Graphics();
  const buildingsLayer = new Graphics();
  const routeLayer = new Graphics();
  const dronesLayer = new Graphics();
  const fxLayer = new Graphics();
  const fogOverlay = new FogOverlay(app.screen.width, app.screen.height);
  const fxState = new FxState();
  try {
    const rings = new Graphics();
    drawRings(rings, arena);
    world.addChild(rings);

    // Слои под туманом войны: сетка, Вельцль, модули, дроны, эффекты.
    world.addChild(openGrid);
    world.addChild(welzlRing);
    world.addChild(buildingsLayer);
    world.addChild(dronesLayer);
    world.addChild(fxLayer);

    redrawBase(openGrid, welzlRing, buildingsLayer, unitVertices, unitRhombuses, hexSize, engine);

    // Контейнер подсветки и дуга маршрута лежат в `topWorld` поверх тумана войны.
    topWorld.addChild(routeLayer);
    const hoverContainer = new Container();
    hoverContainer.visible = false;

    const hoverFull = new Graphics();
    drawScaledPoly(hoverFull, unitVertices, hexSize, 0xffffff, 0xffffff, 0.25);
    hoverContainer.addChild(hoverFull);

    const hoverRhombuses: Graphics[] = [];
    for (const rhombusVerts of unitRhombuses) {
      const rhombus = new Graphics();
      drawScaledPoly(rhombus, rhombusVerts, hexSize, 0xffffff, 0xffffff, 0.35);
      rhombus.visible = false;
      hoverContainer.addChild(rhombus);
      hoverRhombuses.push(rhombus);
    }
    topWorld.addChild(hoverContainer);

    app.stage.addChild(world);
    app.stage.addChild(fogOverlay.sprite);
    app.stage.addChild(topWorld);
    applyCamera(world, topWorld, engine);

    bindStageEvents(
      app,
      world,
      topWorld,
      openGrid,
      welzlRing,
      buildingsLayer,
      routeLayer,
      dronesLayer,
      fxLayer,
      fogOverlay,
      fxState,
      hoverContainer,
      hoverFull,
      hoverRhombuses,
      unitVertices,
      unitRhombuses,
      hexSize,
      engine,
      () => onOutgoing(),
    );
  } finally {
    arena.free();
  }

  return {
    applyCamera: () => applyCamera(world, topWorld, engine),
    redrawBase: () =>
      redrawBase(openGrid, welzlRing, buildingsLayer, unitVertices, unitRhombuses, hexSize, engine),
    setOnOutgoing: (callback: () => void) => {
      onOutgoing = callback;
    },
  };
}

/** Подключает ресайз, зум колесом, единый `PointerEvent` (пан, пинч, клик-действия), hover и клавиши. */
function bindStageEvents(
  app: Application,
  world: Container,
  topWorld: Container,
  openGrid: Graphics,
  welzlRing: Graphics,
  buildingsLayer: Graphics,
  routeLayer: Graphics,
  dronesLayer: Graphics,
  fxLayer: Graphics,
  fogOverlay: FogOverlay,
  fxState: FxState,
  hoverContainer: Container,
  hoverFull: Graphics,
  hoverRhombuses: Graphics[],
  unitVertices: Float32Array,
  unitRhombuses: Float32Array[],
  hexSize: number,
  engine: ClientApp,
  notifyOutgoing: () => void,
): void {
  // Переводит координаты события браузера в CSS-пиксели относительно левого верхнего угла канваса.
  const toCanvasPoint = (event: MouseEvent): [number, number] => {
    const rect = app.canvas.getBoundingClientRect();
    return [event.clientX - rect.left, event.clientY - rect.top];
  };

  // При изменении размера окна сообщаем новые размеры в камеру Rust и обновляем `world`.
  app.renderer.on("resize", () => {
    engine.resize(app.screen.width, app.screen.height);
    applyCamera(world, topWorld, engine);
  });

  // Зум колесом мыши строго к точке под курсором (`passive: false` нужен для `preventDefault()`).
  app.canvas.addEventListener(
    "wheel",
    (event) => {
      event.preventDefault();
      const [sx, sy] = toCanvasPoint(event);
      const factor = event.deltaY < 0 ? 1.12 : 1 / 1.12;

      engine.zoom_at(sx, sy, factor);
      applyCamera(world, topWorld, engine);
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
    if (engine.pointer_down(event.pointerId, sx, sy, event.pointerType, event.button)) {
      redrawBase(openGrid, welzlRing, buildingsLayer, unitVertices, unitRhombuses, hexSize, engine);
      notifyOutgoing();
    }
  });

  app.canvas.addEventListener("pointermove", (event) => {
    const [sx, sy] = toCanvasPoint(event);
    const flags = engine.pointer_move(event.pointerId, sx, sy);
    if ((flags & 1) !== 0) {
      applyCamera(world, topWorld, engine);
    }
    if ((flags & 2) !== 0) {
      redrawBase(openGrid, welzlRing, buildingsLayer, unitVertices, unitRhombuses, hexSize, engine);
      notifyOutgoing();
    }
  });

  app.canvas.addEventListener("pointerup", (event) => {
    if (engine.pointer_up(event.pointerId, event.timeStamp)) {
      applyCamera(world, topWorld, engine);
      redrawBase(openGrid, welzlRing, buildingsLayer, unitVertices, unitRhombuses, hexSize, engine);
      notifyOutgoing();
    }
  });

  app.canvas.addEventListener("pointercancel", (event) => {
    engine.pointer_cancel(event.pointerId);
  });

  app.canvas.addEventListener("pointerleave", () => {
    engine.pointer_leave();
    hoverContainer.visible = false;
  });

  // Клавиатура: `WASD`/Стрелки и тактические хоткеи (`Space`, `Q`/`~`, `E`, `Tab`, `F`, `H`).
  window.addEventListener("keydown", (event) => {
    if (engine.key_down(event.code)) {
      event.preventDefault();
      applyCamera(world, topWorld, engine);
    }
    notifyOutgoing();
  });

  window.addEventListener("keyup", (event) => {
    engine.key_up(event.code);
  });

  // При переключении окна (Alt+Tab) браузер не шлёт `keyup`, поэтому сбрасываем зажатые клавиши.
  window.addEventListener("blur", () => {
    engine.clear_keys();
  });

  // Покадровый цикл PixiJS (60–144 FPS): камера, hover, полярная дуга, эффекты, дроны и туман войны.
  app.ticker.add((ticker) => {
    const dtSec = ticker.deltaMS / 1000;
    if (engine.tick_frame(dtSec)) {
      applyCamera(world, topWorld, engine);
    }
    fxState.pushHitscanShots(engine.take_hitscan_shots_flat());
    fxState.pushMeleeHits(engine.take_melee_hits_flat());
    const meleeOffsets = fxState.step(dtSec);

    updateHover(hoverContainer, hoverFull, hoverRhombuses, engine);
    drawSquadArcAndReticle(routeLayer, engine.squad_target_arc());
    drawDrones(dronesLayer, engine.drones(), meleeOffsets);
    fxState.draw(fxLayer, engine.shields_flat(), engine.teleport_preview_flat());
    fogOverlay.draw(
      app.screen.width,
      app.screen.height,
      world.position.x,
      world.position.y,
      world.scale.x,
      engine.vision_circles_flat(),
    );
  });
}

/** Применяет рассчитанные в Rust сдвиг и масштаб камеры к мировым контейнерам. */
function applyCamera(world: Container, topWorld: Container, engine: ClientApp): void {
  const view = engine.camera_view();
  try {
    world.position.set(view.offset_x, view.offset_y);
    world.scale.set(view.zoom);
    topWorld.position.set(view.offset_x, view.offset_y);
    topWorld.scale.set(view.zoom);
  } finally {
    view.free();
  }
}

/** Перерисовывает все изменяемые слои базы: открытую сетку, круг Вельцля и живые модули. */
function redrawBase(
  openGrid: Graphics,
  welzlRing: Graphics,
  buildingsLayer: Graphics,
  unitHex: Float32Array,
  unitRhombuses: Float32Array[],
  hexSize: number,
  engine: ClientApp,
): void {
  openGrid.clear();
  drawOpenHexes(openGrid, unitHex, engine.open_hex_centers(), hexSize);

  welzlRing.clear();
  const arena = engine.arena_config();
  try {
    welzlRing
      .circle(arena.welzl_x, arena.welzl_y, arena.welzl_radius)
      .stroke({ width: 2, color: 0x22c55e, alpha: 0.45 });
  } finally {
    arena.free();
  }

  redrawBuildings(buildingsLayer, unitHex, unitRhombuses, hexSize, engine);
}

/**
 * Перерисовывает все живые модули базы из `engine.buildings()`.
 * Каждый объект `BuildingView` освобождается через `free()` в `finally`, чтобы не копить мусор в WASM.
 */
function redrawBuildings(
  graphics: Graphics,
  unitHex: Float32Array,
  unitRhombuses: Float32Array[],
  hexSize: number,
  engine: ClientApp,
): void {
  graphics.clear();

  for (const b of engine.buildings()) {
    try {
      const verts = b.rhombus >= 0 ? unitRhombuses[b.rhombus] : unitHex;
      const poly: number[] = [];
      let sumX = 0;
      let sumY = 0;
      for (let i = 0; i < verts.length; i += 2) {
        const px = b.center_x + verts[i] * hexSize;
        const py = b.center_y + verts[i + 1] * hexSize;
        poly.push(px, py);
        sumX += px;
        sumY += py;
      }
      const vCount = verts.length / 2;
      const midX = sumX / vCount;
      const midY = sumY / vCount;

      if (b.is_ruin) {
        graphics
          .poly(poly)
          .fill({ color: 0x1e293b, alpha: 0.62 })
          .stroke({ width: 1.5, color: 0x64748b, alpha: 0.8 });
        continue;
      }

      const style = BUILDING_COLORS[b.kind] ?? BUILDING_COLORS[0];
      const strokeColor = b.is_mine
        ? style.stroke
        : (PLAYER_COLORS[b.color_id % PLAYER_COLORS.length] ?? 0xf87171);

      graphics
        .poly(poly)
        .fill({ color: style.fill, alpha: 0.92 })
        .stroke({ width: b.is_mine ? 2 : 2.5, color: strokeColor });

      // Яркая белая рамка вокруг выделенного своего модуля.
      if (b.is_selected) {
        graphics.poly(poly).stroke({ width: 3.5, color: 0xffffff, alpha: 0.95 });
      }

      // Индикатор уровня здания (золотые точки для Lv2 и Lv3).
      if (b.level >= 2) {
        const dots = Math.min(b.level, 3);
        const spacing = 7;
        const startX = midX - ((dots - 1) * spacing) * 0.5;
        for (let d = 0; d < dots; d += 1) {
          graphics.circle(startX + d * spacing, midY, 2.6).fill({ color: 0xfacc15, alpha: 0.95 });
        }
      }

      // Мини-полоска HP, если модуль повреждён.
      if (b.hp_ratio < 0.995) {
        const barW = b.rhombus >= 0 ? 22 : 34;
        const barY = midY - (b.rhombus >= 0 ? 12 : hexSize * 0.58);
        graphics
          .rect(midX - barW * 0.5, barY, barW, 4)
          .fill({ color: 0x0f172a, alpha: 0.85 })
          .rect(midX - barW * 0.5, barY, barW * Math.max(0, b.hp_ratio), 4)
          .fill({ color: b.hp_ratio > 0.4 ? 0x22c55e : 0xef4444, alpha: 0.95 });
      }
    } finally {
      b.free();
    }
  }
}

/**
 * Спрашивает у Rust ближайший слот под курсором, двигает `hoverContainer`,
 * переключает форму (целый гекс или один из 3 ромбов) и красит в зелёный/красный по `can_place`.
 */
function updateHover(
  hoverContainer: Container,
  hoverFull: Graphics,
  hoverRhombuses: Graphics[],
  engine: ClientApp,
): void {
  const snap = engine.hover_hex();
  if (snap === undefined) {
    hoverContainer.visible = false;
    return;
  }

  try {
    const tint = snap.can_place ? PREVIEW_VALID_COLOR : PREVIEW_INVALID_COLOR;
    hoverContainer.position.set(snap.center_x, snap.center_y);
    hoverContainer.visible = true;

    hoverFull.visible = snap.rhombus < 0;
    hoverFull.tint = tint;
    for (let i = 0; i < hoverRhombuses.length; i += 1) {
      hoverRhombuses[i].visible = i === snap.rhombus;
      hoverRhombuses[i].tint = tint;
    }
  } finally {
    snap.free();
  }
}

/** Рисует 3 статических кольца арены (`ring1`, `ring2`, граница карты). */
function drawRings(graphics: Graphics, arena: ArenaConfig): void {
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
