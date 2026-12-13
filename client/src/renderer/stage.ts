/**
 * Сцена PixiJS v8 (`GameStage`): слои арены, база, дроны, эффекты, туман войны и проброс событий в Rust.
 * Никакой игровой логики в TS: 1 вызов `engine.step_frame(dtSec)` на кадр возвращает весь `FrameView`.
 */
import { type Application, Container, Graphics } from "pixi.js";
import type { ClientApp } from "../wasm-pkg/stratio_wasm";
import { drawDrones, drawSquadArcAndReticle } from "./drones";
import { FogOverlay } from "./fog";
import { FxState } from "./fx";
import { playerColorHex } from "./palette";
import type { ArenaConfig, BuildingView, FrameView } from "./types";

const BUILDING_COLORS: ReadonlyArray<{ fill: number; stroke: number }> = [
  { fill: 0x1a2639, stroke: 0x4cc9f0 }, // 0: Ядро
  { fill: 0x164e63, stroke: 0x38bdf8 }, // 1: Генератор (ромб)
  { fill: 0x451a03, stroke: 0xf59e0b }, // 2: Турель
  { fill: 0x14532d, stroke: 0x22c55e }, // 3: Казарма
  { fill: 0x3b0764, stroke: 0xc084fc }, // 4: Узел
  { fill: 0x450a0a, stroke: 0xf87171 }, // 5: Движок
];

const PREVIEW_VALID_COLOR = 0x22c55e;
const PREVIEW_INVALID_COLOR = 0xef4444;

export interface StageHandle {
  markBaseDirty(): void;
  setOnOutgoing(callback: () => void): void;
}

export function mountStage(app: Application, engine: ClientApp): StageHandle {
  return new GameStage(app, engine);
}

class GameStage implements StageHandle {
  private readonly world = new Container();
  private readonly topWorld = new Container();
  private readonly openGrid = new Graphics();
  private readonly welzlRing = new Graphics();
  private readonly buildingsLayer = new Graphics();
  private readonly routeLayer = new Graphics();
  private readonly dronesLayer = new Graphics();
  private readonly fxLayer = new Graphics();
  private readonly hoverContainer = new Container();
  private readonly hoverFull = new Graphics();
  private readonly hoverRhombuses: Graphics[] = [];
  private readonly fogOverlay: FogOverlay;
  private readonly fxState = new FxState();
  private readonly unitHex: Float32Array;
  private readonly unitRhombuses: Float32Array[];
  private readonly hexSize: number;
  private onOutgoing: () => void = () => {};
  private baseDirty = true;

  constructor(
    private readonly app: Application,
    private readonly engine: ClientApp,
  ) {
    this.unitHex = engine.unit_hex_vertices();
    this.unitRhombuses = [0, 1, 2].map((s) => engine.unit_rhombus_vertices(s));
    const arena = engine.arena_config() as ArenaConfig;
    this.hexSize = arena.hex_size;
    this.fogOverlay = new FogOverlay(app.screen.width, app.screen.height);

    const rings = new Graphics();
    rings.circle(0, 0, arena.ring1_radius).stroke({ width: 14, color: 0x38bdf8, alpha: 0.45 });
    rings.circle(0, 0, arena.ring2_radius).stroke({ width: 14, color: 0xf59e0b, alpha: 0.45 });
    rings.circle(0, 0, arena.map_radius).stroke({ width: 22, color: 0xef4444, alpha: 0.75 });
    this.world.addChild(
      rings,
      this.openGrid,
      this.welzlRing,
      this.buildingsLayer,
      this.dronesLayer,
      this.fxLayer,
    );

    this.hoverContainer.visible = false;
    drawScaledPoly(this.hoverFull, this.unitHex, this.hexSize, 0xffffff, 0xffffff, 0.25);
    this.hoverContainer.addChild(this.hoverFull);
    for (const verts of this.unitRhombuses) {
      const rh = new Graphics();
      drawScaledPoly(rh, verts, this.hexSize, 0xffffff, 0xffffff, 0.35);
      rh.visible = false;
      this.hoverContainer.addChild(rh);
      this.hoverRhombuses.push(rh);
    }
    this.topWorld.addChild(this.routeLayer, this.hoverContainer);
    app.stage.addChild(this.world, this.fogOverlay.sprite, this.topWorld);
    this.bindEvents();
  }

  markBaseDirty(): void {
    this.baseDirty = true;
  }

  setOnOutgoing(callback: () => void): void {
    this.onOutgoing = callback;
  }

  private bindEvents(): void {
    const canvas = this.app.canvas;
    const toPoint = (e: MouseEvent): [number, number] => {
      const r = canvas.getBoundingClientRect();
      return [e.clientX - r.left, e.clientY - r.top];
    };

    this.app.renderer.on("resize", () => this.engine.resize(this.app.screen.width, this.app.screen.height));
    canvas.addEventListener("contextmenu", (e) => e.preventDefault());
    canvas.addEventListener(
      "wheel",
      (e) => {
        e.preventDefault();
        const [sx, sy] = toPoint(e);
        this.engine.zoom_at(sx, sy, e.deltaY < 0 ? 1.12 : 1 / 1.12);
      },
      { passive: false },
    );

    canvas.addEventListener("pointerdown", (e) => {
      const [sx, sy] = toPoint(e);
      try {
        canvas.setPointerCapture(e.pointerId);
      } catch {
        // Некоторые мобильные браузеры отклоняют capture на синтетическом событии.
      }
      if (this.engine.pointer_down(e.pointerId, sx, sy, e.pointerType, e.button)) {
        this.baseDirty = true;
        this.onOutgoing();
      }
    });

    canvas.addEventListener("pointermove", (e) => {
      const [sx, sy] = toPoint(e);
      if (this.engine.pointer_move(e.pointerId, sx, sy)) {
        this.baseDirty = true;
        this.onOutgoing();
      }
    });

    canvas.addEventListener("pointerup", (e) => {
      if (this.engine.pointer_up(e.pointerId, e.timeStamp)) {
        this.baseDirty = true;
        this.onOutgoing();
      }
    });

    canvas.addEventListener("pointercancel", (e) => this.engine.pointer_cancel(e.pointerId));
    canvas.addEventListener("pointerleave", () => {
      this.engine.pointer_leave();
      this.hoverContainer.visible = false;
    });

    window.addEventListener("keydown", (e) => {
      if (this.engine.key_down(e.code)) {
        e.preventDefault();
      }
      this.onOutgoing();
    });
    window.addEventListener("keyup", (e) => this.engine.key_up(e.code));
    window.addEventListener("blur", () => this.engine.clear_keys());

    this.app.ticker.add((ticker) => this.renderFrame(ticker.deltaMS / 1000));
  }

  private renderFrame(dtSec: number): void {
    const frame = this.engine.step_frame(dtSec) as FrameView;
    const { offset_x, offset_y, zoom } = frame.camera;
    this.world.position.set(offset_x, offset_y);
    this.world.scale.set(zoom);
    this.topWorld.position.set(offset_x, offset_y);
    this.topWorld.scale.set(zoom);

    if (this.baseDirty || frame.bases_moved) {
      this.redrawBase();
      this.baseDirty = false;
    }

    this.fxState.pushHitscanShots(frame.hitscan_shots);
    this.fxState.pushMeleeHits(frame.melee_hits);
    const meleeOffsets = this.fxState.step(dtSec);

    this.updateHover(frame.hover);
    drawSquadArcAndReticle(this.routeLayer, this.engine.squad_target_arc());
    drawDrones(this.dronesLayer, frame.drones, meleeOffsets);
    this.fxState.draw(this.fxLayer, frame.shields, frame.teleport);
    this.fogOverlay.draw(
      this.app.screen.width,
      this.app.screen.height,
      offset_x,
      offset_y,
      zoom,
      this.engine.vision_circles_flat(),
    );
  }

  private redrawBase(): void {
    this.openGrid.clear();
    drawOpenHexes(this.openGrid, this.unitHex, this.engine.open_hex_centers(), this.hexSize);

    const arena = this.engine.arena_config() as ArenaConfig;
    this.welzlRing.clear();
    this.welzlRing
      .circle(arena.welzl_x, arena.welzl_y, arena.welzl_radius)
      .stroke({ width: 2, color: 0x22c55e, alpha: 0.45 });

    this.redrawBuildings(this.engine.buildings() as BuildingView[]);
  }

  private redrawBuildings(buildings: ReadonlyArray<BuildingView>): void {
    const g = this.buildingsLayer;
    g.clear();

    for (const b of buildings) {
      const verts = b.rhombus >= 0 ? this.unitRhombuses[b.rhombus] : this.unitHex;
      const poly: number[] = [];
      let sumX = 0;
      let sumY = 0;
      for (let i = 0; i < verts.length; i += 2) {
        const px = b.center_x + verts[i] * this.hexSize;
        const py = b.center_y + verts[i + 1] * this.hexSize;
        poly.push(px, py);
        sumX += px;
        sumY += py;
      }
      const midX = sumX / (verts.length / 2);
      const midY = sumY / (verts.length / 2);

      if (b.is_ruin) {
        g.poly(poly)
          .fill({ color: 0x1e293b, alpha: 0.62 })
          .stroke({ width: 1.5, color: 0x64748b, alpha: 0.8 });
        continue;
      }

      const style = BUILDING_COLORS[b.kind] ?? BUILDING_COLORS[0];
      g.poly(poly)
        .fill({ color: style.fill, alpha: 0.92 })
        .stroke({ width: b.is_mine ? 2 : 2.5, color: b.is_mine ? style.stroke : playerColorHex(b.color_id) });

      if (b.is_selected) {
        g.poly(poly).stroke({ width: 3.5, color: 0xffffff, alpha: 0.95 });
      }
      if (b.level >= 2) {
        const dots = Math.min(b.level, 3);
        const startX = midX - (dots - 1) * 3.5;
        for (let d = 0; d < dots; d += 1) {
          g.circle(startX + d * 7, midY, 2.6).fill({ color: 0xfacc15, alpha: 0.95 });
        }
      }
      if (b.hp_ratio < 0.995) {
        const barW = b.rhombus >= 0 ? 22 : 34;
        const barY = midY - (b.rhombus >= 0 ? 12 : this.hexSize * 0.58);
        g.rect(midX - barW * 0.5, barY, barW, 4)
          .fill({ color: 0x0f172a, alpha: 0.85 })
          .rect(midX - barW * 0.5, barY, barW * Math.max(0, b.hp_ratio), 4)
          .fill({ color: b.hp_ratio > 0.4 ? 0x22c55e : 0xef4444, alpha: 0.95 });
      }
    }
  }

  private updateHover(snap: FrameView["hover"]): void {
    if (!snap) {
      this.hoverContainer.visible = false;
      return;
    }
    const tint = snap.can_place ? PREVIEW_VALID_COLOR : PREVIEW_INVALID_COLOR;
    this.hoverContainer.position.set(snap.center_x, snap.center_y);
    this.hoverContainer.visible = true;
    this.hoverFull.visible = snap.rhombus < 0;
    this.hoverFull.tint = tint;
    for (let i = 0; i < this.hoverRhombuses.length; i += 1) {
      this.hoverRhombuses[i].visible = i === snap.rhombus;
      this.hoverRhombuses[i].tint = tint;
    }
  }
}

function drawOpenHexes(
  graphics: Graphics,
  unitVertices: Float32Array,
  centers: Float32Array,
  hexSize: number,
): void {
  for (let c = 0; c < centers.length; c += 2) {
    const poly: number[] = [];
    for (let i = 0; i < unitVertices.length; i += 2) {
      poly.push(centers[c] + unitVertices[i] * hexSize, centers[c + 1] + unitVertices[i + 1] * hexSize);
    }
    graphics
      .poly(poly)
      .fill({ color: 0x38bdf8, alpha: 0.05 })
      .stroke({ width: 1.5, color: 0x38bdf8, alpha: 0.28 });
  }
}

function drawScaledPoly(
  graphics: Graphics,
  unitVertices: Float32Array,
  radius: number,
  fillColor: number,
  strokeColor: number,
  fillAlpha: number,
): void {
  const scaled: number[] = [];
  for (let i = 0; i < unitVertices.length; i += 1) {
    scaled.push(unitVertices[i] * radius);
  }
  graphics.poly(scaled).fill({ color: fillColor, alpha: fillAlpha }).stroke({ width: 2, color: strokeColor });
}
