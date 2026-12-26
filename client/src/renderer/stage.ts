/**
 * Сцена PixiJS v8 (`GameStage`): арена в стиле прототипа (`#121316`, сетка 100 px, 3 кольца + `r_eq`),
 * полигональные периметры баз, линии связи Узлов, 6 зданий, 3 дрона, Аттракторы, FX, туман войны
 * и проброс ввода в Rust. Ровно 1 вызов `engine.step_frame(dtSec)` на кадр возвращает весь `FrameView`.
 */
import { type Application, Container, Graphics, Text, UPDATE_PRIORITY } from "pixi.js";
import type { FrameProfile } from "../hud/debug_overlay";
import type {
  ArenaConfigView,
  BaseOverlayView,
  ClientApp,
  HoverSnapView,
  ModeToastView,
  ToolBadgeView,
} from "../wasm-pkg/stratio_wasm";
import { drawBuildings } from "./buildings";
import { drawDrones, drawRouteArcs } from "./drones";
import { FogOverlay } from "./fog";
import {
  drawAttractors,
  drawCrystals,
  drawEdgeZoomRulers,
  drawNearestBeaconIndicator,
  FxState,
} from "./fx";
import { getPlayerTheme } from "./palette";
import { drawDashedCircle, drawProgressArc, scalePoly } from "./primitives";
import { SpritePool, TextureCache } from "./sprites";

const GRID_STEP_PX = 100;
const HOVER_VALID_BUILD = 0x81c995;
const HOVER_INVALID = 0xf28b82;
const HOVER_UPGRADE = 0x34e5b5;
const HOVER_SELL = 0xff7a92;
const BADGE_ENERGY_COLOR = 0xfbbf24;
const BADGE_ESSENCE_COLOR = 0xf87171;
const MODE_TOAST_ENERGY_COLOR = 0xe8c584;

interface ToolBadgeNode {
  wrap: Container;
  energyText: Text;
  essenceText: Text;
}

interface ModeToastNode {
  wrap: Container;
  bg: Graphics;
  titleText: Text;
  bolt: Graphics;
  costText: Text;
  sig: string;
}

interface TerritoryNode {
  gfx: Graphics;
  sig: string;
}

export interface StageHandle {
  setActive(active: boolean): void;
  setOnOutgoing(callback: () => void): void;
  setOnHudDirty(callback: () => void): void;
  setOnProfile(callback: ((p: FrameProfile) => void) | null): void;
  resetFx(): void;
}

export function mountStage(app: Application, engine: ClientApp, arena: ArenaConfigView): StageHandle {
  return new GameStage(app, engine, arena);
}

class GameStage implements StageHandle {
  private readonly world = new Container();
  private readonly topWorld = new Container();
  private readonly territoryLayer = new Container();
  private readonly territoryNodes = new Map<number, TerritoryNode>();
  private readonly textures: TextureCache;
  private readonly buildingsSprites = new SpritePool();
  private readonly buildingsLayer = new Graphics();
  private readonly routeLayer = new Graphics();
  private readonly dronesSprites = new SpritePool();
  private readonly dronesLayer = new Graphics();
  private readonly crystalsSprites = new SpritePool();
  private readonly fxLayer = new Graphics();
  private readonly attractorsLayer = new Graphics();
  private readonly hudFxLayer = new Graphics();
  private readonly edgeZoomLabel: Text;
  private readonly hoverLayer = new Graphics();
  private readonly labelsLayer = new Container();
  private readonly toolBadgeLayer = new Container();
  private readonly baseLabels = new Map<number, Text>();
  private readonly toolBadges: ToolBadgeNode[] = [];
  private readonly modeToastLayer = new Container();
  private readonly modeToastNodes: ModeToastNode[] = [];
  private readonly fogOverlay: FogOverlay;
  private readonly fxState = new FxState();
  private readonly unitHex: Float32Array;
  private readonly unitRhombuses: Float32Array[];
  private readonly hexSize: number;
  private active = false;
  private canvasRect: DOMRect | null = null;
  private onOutgoing: () => void = () => {};
  private onHudDirty: () => void = () => {};
  private onProfile: ((p: FrameProfile) => void) | null = null;
  private profileTickerBound = false;
  private lastRenderEndMs = 0;
  private pendingProfile: FrameProfile | null = null;

  constructor(
    private readonly app: Application,
    private readonly engine: ClientApp,
    private readonly arena: ArenaConfigView,
  ) {
    this.unitHex = engine.unit_hex_vertices();
    this.unitRhombuses = [0, 1, 2].map((s) => engine.unit_rhombus_vertices(s));
    this.hexSize = arena.hex_size;
    this.textures = new TextureCache(app.renderer);
    this.fogOverlay = new FogOverlay(app.screen.width, app.screen.height);

    const { bgLayer, borderLayer } = buildArenaStaticLayers(arena);
    this.world.addChild(
      bgLayer,
      this.territoryLayer,
      this.buildingsSprites.container,
      this.buildingsLayer,
      this.dronesSprites.container,
      this.dronesLayer,
      this.crystalsSprites.container,
      this.fxLayer,
      this.labelsLayer,
    );
    this.topWorld.addChild(
      borderLayer,
      this.attractorsLayer,
      this.routeLayer,
      this.hoverLayer,
      this.toolBadgeLayer,
      this.modeToastLayer,
    );
    this.edgeZoomLabel = new Text({
      text: "",
      style: {
        fontFamily: "ui-monospace, SFMono-Regular, Menlo, monospace",
        fontSize: 11,
        fontWeight: "600",
        fill: 0xe2e6ed,
      },
    });
    this.edgeZoomLabel.visible = false;
    app.stage.addChild(
      this.world,
      this.fogOverlay.sprite,
      this.topWorld,
      this.hudFxLayer,
      this.edgeZoomLabel,
    );
    this.bindEvents();
  }

  setActive(active: boolean): void {
    this.active = active;
    if (active) {
      this.canvasRect = this.app.canvas.getBoundingClientRect();
      this.fxState.invalidateHudTargets();
      this.app.ticker.start();
    } else {
      this.app.ticker.stop();
      this.engine.clear_keys();
    }
  }

  setOnOutgoing(callback: () => void): void {
    this.onOutgoing = callback;
  }

  setOnHudDirty(callback: () => void): void {
    this.onHudDirty = callback;
  }

  setOnProfile(callback: ((p: FrameProfile) => void) | null): void {
    this.onProfile = callback;
    if (callback !== null && !this.profileTickerBound) {
      this.profileTickerBound = true;
      // Приоритет UTILITY выполняется сразу после встроенного app.render() (приоритет LOW).
      this.app.ticker.add(
        () => {
          if (this.pendingProfile !== null) {
            this.pendingProfile.pixi = performance.now() - this.lastRenderEndMs;
            this.onProfile?.(this.pendingProfile);
            this.pendingProfile = null;
          }
        },
        undefined,
        UPDATE_PRIORITY.UTILITY,
      );
    }
  }

  resetFx(): void {
    this.fxState.reset();
  }

  private getCanvasRect(): DOMRect {
    if (!this.canvasRect) {
      this.canvasRect = this.app.canvas.getBoundingClientRect();
    }
    return this.canvasRect;
  }

  private bindEvents(): void {
    const canvas = this.app.canvas;
    const toPoint = (e: MouseEvent): [number, number] => {
      const r = this.getCanvasRect();
      return [e.clientX - r.left, e.clientY - r.top];
    };

    this.app.renderer.on("resize", () => {
      this.canvasRect = canvas.getBoundingClientRect();
      this.fxState.invalidateHudTargets();
      this.engine.resize(this.app.screen.width, this.app.screen.height);
    });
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
        this.onOutgoing();
        this.onHudDirty();
      }
    });

    canvas.addEventListener("pointermove", (e) => {
      const [sx, sy] = toPoint(e);
      if (this.engine.pointer_move(e.pointerId, sx, sy)) {
        this.onOutgoing();
        this.onHudDirty();
      }
    });

    canvas.addEventListener("pointerup", (e) => {
      if (this.engine.pointer_up(e.pointerId, e.timeStamp)) {
        this.onOutgoing();
        this.onHudDirty();
      }
    });

    canvas.addEventListener("touchend", (e) => e.preventDefault(), { passive: false });

    canvas.addEventListener("pointercancel", (e) => this.engine.pointer_cancel(e.pointerId));
    canvas.addEventListener("pointerleave", () => {
      this.engine.pointer_leave();
      this.hoverLayer.clear();
    });

    window.addEventListener("keydown", (e) => {
      if (!this.active) {
        return;
      }
      if (this.engine.key_down(e.code)) {
        e.preventDefault();
      }
      this.onOutgoing();
      this.onHudDirty();
    });
    window.addEventListener("keyup", (e) => {
      if (!this.active) {
        return;
      }
      this.engine.key_up(e.code);
    });
    window.addEventListener("blur", () => this.engine.clear_keys());

    this.app.ticker.add((ticker) => this.renderFrame(ticker.deltaMS / 1000));
  }

  private renderFrame(dtSec: number): void {
    const prof = this.onProfile !== null;
    const t0 = prof ? performance.now() : 0;
    const frame = this.engine.step_frame(dtSec);
    const t1 = prof ? performance.now() : 0;
    if (frame.haptic_pulse) {
      this.onOutgoing();
      this.onHudDirty();
      navigator.vibrate?.(15);
    }
    const { offset_x, offset_y, zoom } = frame.camera;
    this.world.position.set(offset_x, offset_y);
    this.world.scale.set(zoom);
    this.topWorld.position.set(offset_x, offset_y);
    this.topWorld.scale.set(zoom);

    this.drawBaseOverlays(frame.base_overlays, frame.grid_mode);
    drawBuildings(
      this.buildingsSprites,
      this.buildingsLayer,
      this.textures,
      frame.buildings,
      this.unitHex,
      this.unitRhombuses,
      this.hexSize,
      frame.anim_time,
    );
    const t2 = prof ? performance.now() : 0;

    this.fxState.pushHitscanShots(frame.hitscan_shots);
    this.fxState.pushMeleeHits(frame.melee_hits, frame.drones);
    if (frame.reward_bursts.length > 0) {
      this.fxState.pushRewardBursts(
        frame.reward_bursts,
        offset_x,
        offset_y,
        zoom,
        this.getCanvasRect(),
      );
    }
    const meleeOffsets = this.fxState.step(dtSec);

    this.drawHover(frame.hover);
    this.drawToolBadges(frame.tool_badges);
    this.drawModeToasts(frame.mode_toasts);
    drawRouteArcs(this.routeLayer, frame.squad_arc, frame.base_arc);
    drawDrones(
      this.dronesSprites,
      this.dronesLayer,
      this.textures,
      frame.drones,
      meleeOffsets,
      frame.anim_time,
    );
    const t3 = prof ? performance.now() : 0;

    this.fxLayer.clear();
    drawCrystals(
      this.crystalsSprites,
      this.fxLayer,
      this.textures,
      frame.crystals,
      frame.anim_time,
    );
    this.fxState.draw(
      this.fxLayer,
      frame.shields,
      frame.teleport,
      frame.enemy_teleports,
      frame.vision_circles,
    );
    this.attractorsLayer.clear();
    const camCenterX = (this.app.screen.width * 0.5 - offset_x) / zoom;
    const camCenterY = (this.app.screen.height * 0.5 - offset_y) / zoom;
    const viewDiag = Math.hypot(this.app.screen.width, this.app.screen.height) / zoom;
    drawAttractors(
      this.attractorsLayer,
      frame.attractors,
      this.arena,
      frame.anim_time,
      camCenterX,
      camCenterY,
      viewDiag,
    );
    this.fxState.drawHudParticles(this.hudFxLayer);
    drawNearestBeaconIndicator(
      this.hudFxLayer,
      frame.attractors,
      offset_x,
      offset_y,
      zoom,
      this.app.screen.width,
      this.app.screen.height,
      frame.anim_time,
    );
    drawEdgeZoomRulers(
      this.hudFxLayer,
      zoom,
      frame.edge_zoom_side,
      this.app.screen.width,
      this.app.screen.height,
    );
    if (frame.edge_zoom_side !== 0 && this.app.screen.width <= 760) {
      const cy = Math.max(
        150,
        Math.min(Math.max(150, this.app.screen.height - 190), this.app.screen.height * 0.48),
      );
      const labelText = `${zoom.toFixed(1)}×`;
      if (this.edgeZoomLabel.text !== labelText) {
        this.edgeZoomLabel.text = labelText;
      }
      this.edgeZoomLabel.anchor.set(frame.edge_zoom_side < 0 ? 0 : 1, 0.5);
      this.edgeZoomLabel.position.set(
        frame.edge_zoom_side < 0 ? 26 : this.app.screen.width - 26,
        cy,
      );
      this.edgeZoomLabel.visible = true;
    } else {
      this.edgeZoomLabel.visible = false;
    }
    if (frame.long_press) {
      const { x, y, progress } = frame.long_press;
      this.hudFxLayer
        .circle(x, y, 22)
        .fill({ color: 0xa8c7fa, alpha: 0.12 })
        .stroke({ width: 3, color: 0x0e1013, alpha: 0.55 });
      drawProgressArc(this.hudFxLayer, x, y, 22, Math.max(0.05, progress), 3, 0xa8c7fa, 0.95);
    }
    const t4 = prof ? performance.now() : 0;

    this.fogOverlay.draw(
      this.app.screen.width,
      this.app.screen.height,
      offset_x,
      offset_y,
      zoom,
      frame.vision_circles,
    );

    if (prof) {
      const t5 = performance.now();
      let hexes = 0;
      for (const o of frame.base_overlays) {
        hexes += o.hex_centers.length >> 1;
      }
      this.lastRenderEndMs = t5;
      this.pendingProfile = {
        wasm: t1 - t0,
        base: t2 - t1,
        drones: t3 - t2,
        fx: t4 - t3,
        fog: t5 - t4,
        js: t5 - t0,
        pixi: 0,
        vis_b: frame.buildings.length,
        vis_d: frame.drones.length,
        vis_c: Math.floor(frame.vision_circles.length / 3),
        hexes,
      };
    }
  }

  private drawBaseOverlays(overlays: ReadonlyArray<BaseOverlayView>, gridMode: number): void {
    const seenTerritories = new Set<number>();
    const seenLabels = new Set<number>();

    for (const o of overlays) {
      const accent = getPlayerTheme(o.is_mine, o.color_id).accent;

      if (o.hex_centers.length >= 2) {
        seenTerritories.add(o.player_id);
        const refX = o.hex_centers[0];
        const refY = o.hex_centers[1];
        const sig = buildTerritorySignature(o, gridMode, refX, refY);

        let node = this.territoryNodes.get(o.player_id);
        if (!node) {
          const gfx = new Graphics();
          this.territoryLayer.addChild(gfx);
          node = { gfx, sig: "" };
          this.territoryNodes.set(o.player_id, node);
        }

        if (node.sig !== sig) {
          this.redrawTerritoryNode(node.gfx, o, gridMode, accent, refX, refY);
          node.sig = sig;
        }
        node.gfx.position.set(refX, refY);
      }

      // 4. Подпись игрока над базой (корона и золото для лидера #1).
      if (o.nickname) {
        seenLabels.add(o.player_id);
        let label = this.baseLabels.get(o.player_id);
        if (!label) {
          label = new Text({
            text: "",
            style: { fontFamily: "system-ui, sans-serif", fontSize: 13, fontWeight: "600", fill: 0xe2e8f0 },
          });
          label.anchor.set(0.5, 1);
          this.labelsLayer.addChild(label);
          this.baseLabels.set(o.player_id, label);
        }
        const text = o.is_leader ? `👑 ${o.nickname}` : o.nickname;
        if (label.text !== text) {
          label.text = text;
        }
        const nextFill = o.is_leader ? 0xe8c584 : accent;
        if (label.style.fill !== nextFill) {
          label.style.fill = nextFill;
        }
        label.position.set(o.label_x, o.label_y);
      }
    }

    for (const [id, node] of this.territoryNodes) {
      if (!seenTerritories.has(id)) {
        this.territoryLayer.removeChild(node.gfx);
        node.gfx.destroy();
        this.territoryNodes.delete(id);
      }
    }

    for (const [id, label] of this.baseLabels) {
      if (!seenLabels.has(id)) {
        this.labelsLayer.removeChild(label);
        label.destroy();
        this.baseLabels.delete(id);
      }
    }
  }

  private redrawTerritoryNode(
    g: Graphics,
    o: BaseOverlayView,
    gridMode: number,
    accent: number,
    refX: number,
    refY: number,
  ): void {
    g.clear();

    // 1. Заливка территории и внутренняя сетка гексов/ромбов в локальных координатах относительно `(refX, refY)`.
    for (let i = 0; i < o.hex_centers.length; i += 2) {
      const cx = o.hex_centers[i] - refX;
      const cy = o.hex_centers[i + 1] - refY;
      const poly = scalePoly(this.unitHex, cx, cy, this.hexSize);
      if (o.is_mine && gridMode === 1) {
        const occupied = o.occupied_flags[i / 2] === 1;
        g.poly(poly)
          .fill({ color: occupied ? 0x0d0e11 : accent, alpha: occupied ? 0.24 : 0.08 })
          .stroke({ width: 1.2, color: accent, alpha: occupied ? 0.14 : 0.44 });
        if (!occupied) {
          g.circle(cx, cy, 2.2).fill({ color: accent, alpha: 0.45 });
        }
      } else {
        g.poly(poly).fill({ color: accent, alpha: 0.08 });
        if (o.is_mine) {
          g.stroke({ width: 1, color: accent, alpha: 0.11 });
          if (gridMode === 2) {
            for (const rh of this.unitRhombuses) {
              g.poly(scalePoly(rh, cx, cy, this.hexSize)).stroke({ width: 1, color: accent, alpha: 0.24 });
            }
          }
        }
      }
    }

    // 2. Линии связи Узлов.
    if (o.node_links.length >= 4) {
      for (let i = 0; i + 3 < o.node_links.length; i += 4) {
        g.moveTo(o.node_links[i] - refX, o.node_links[i + 1] - refY).lineTo(
          o.node_links[i + 2] - refX,
          o.node_links[i + 3] - refY,
        );
      }
      g.stroke({ width: 1.6, color: accent, alpha: 0.26 });
    }

    // 3. Внешний полигональный периметр открытых гексов.
    if (o.perimeter_edges.length >= 4) {
      for (let i = 0; i + 3 < o.perimeter_edges.length; i += 4) {
        g.moveTo(o.perimeter_edges[i] - refX, o.perimeter_edges[i + 1] - refY).lineTo(
          o.perimeter_edges[i + 2] - refX,
          o.perimeter_edges[i + 3] - refY,
        );
      }
      g.stroke({ width: 2.2, color: accent, alpha: 0.78 });
    }
  }

  private drawToolBadges(badges: ToolBadgeView[]): void {
    for (let i = 0; i < badges.length; i++) {
      let node = this.toolBadges[i];
      if (!node) {
        const wrap = new Container();
        const energyText = makeBadgeText(BADGE_ENERGY_COLOR);
        const essenceText = makeBadgeText(BADGE_ESSENCE_COLOR);
        wrap.addChild(energyText, essenceText);
        this.toolBadgeLayer.addChild(wrap);
        node = { wrap, energyText, essenceText };
        this.toolBadges.push(node);
      }

      const b = badges[i];
      const hasE = b.energy !== 0;
      const hasS = b.essence !== 0;
      node.wrap.visible = true;
      node.wrap.alpha = b.affordable ? 1.0 : 0.45;
      node.wrap.position.set(b.x, b.y);

      node.energyText.visible = hasE;
      if (hasE) {
        const txt = formatSigned(b.energy);
        if (node.energyText.text !== txt) node.energyText.text = txt;
        node.energyText.position.set(0, hasS ? -6.5 : 0);
      }

      node.essenceText.visible = hasS;
      if (hasS) {
        const txt = formatSigned(b.essence);
        if (node.essenceText.text !== txt) node.essenceText.text = txt;
        node.essenceText.position.set(0, hasE ? 6.5 : 0);
      }
    }

    for (let i = badges.length; i < this.toolBadges.length; i++) {
      this.toolBadges[i].wrap.visible = false;
    }
  }

  private drawModeToasts(toasts: ModeToastView[]): void {
    for (let i = 0; i < toasts.length; i++) {
      let node = this.modeToastNodes[i];
      if (!node) {
        node = createModeToastNode();
        this.modeToastLayer.addChild(node.wrap);
        this.modeToastNodes.push(node);
      }

      const toast = toasts[i];
      node.wrap.visible = true;
      node.wrap.position.set(toast.x, toast.y);
      node.wrap.alpha = toast.alpha;

      const c = toast.energy_cost;
      const costNum = Number.isInteger(c) ? String(c) : c.toFixed(1).replace(/\.0$/, "");
      const titleStr = `${toast.title} ·`;
      const costStr = `${costNum}${toast.unit}`;
      const sig = `${titleStr}|${costStr}`;
      if (node.sig !== sig) {
        node.sig = sig;
        node.titleText.text = titleStr;
        node.costText.text = costStr;

        const padX = 9;
        const gap = 4;
        const boltW = 8;
        const pillH = 22;
        const titleW = node.titleText.width;
        const costW = node.costText.width;
        const totalW = padX * 2 + titleW + gap + boltW + 2 + costW;
        const left = -totalW * 0.5;
        const centerY = -pillH * 0.5;

        node.bg.clear();
        node.bg
          .roundRect(left, -pillH, totalW, pillH, pillH * 0.5)
          .fill({ color: 0x1a1c20, alpha: 0.94 })
          .stroke({ width: 1, color: 0x2d323b, alpha: 1 });

        node.titleText.position.set(left + padX, centerY);
        node.bolt.position.set(left + padX + titleW + gap, centerY);
        node.costText.position.set(left + padX + titleW + gap + boltW + 2, centerY);
      }
    }

    for (let i = toasts.length; i < this.modeToastNodes.length; i++) {
      this.modeToastNodes[i].wrap.visible = false;
    }
  }

  private drawHover(snap: HoverSnapView | null | undefined): void {
    const g = this.hoverLayer;
    g.clear();
    if (!snap) {
      return;
    }

    let color = snap.can_place ? HOVER_VALID_BUILD : HOVER_INVALID;
    if (snap.can_place && snap.tool_code === 5) {
      color = HOVER_UPGRADE;
    } else if (snap.can_place && snap.tool_code === 7) {
      color = HOVER_SELL;
    }

    // Новые открываемые гексы при превью Узла.
    for (let i = 0; i < snap.new_hex_centers.length; i += 2) {
      const poly = scalePoly(this.unitHex, snap.new_hex_centers[i], snap.new_hex_centers[i + 1], this.hexSize);
      g.poly(poly)
        .fill({ color: 0xa8c7fa, alpha: 0.08 })
        .stroke({ width: 1.5, color: 0xa8c7fa, alpha: 0.5 });
    }

    // Пунктирный круг дальности Турели.
    if (snap.range > 0) {
      drawDashedCircle(g, snap.center_x, snap.center_y, snap.range, 10, 8, 1.5, color, 0.55);
    }

    const verts = snap.rhombus >= 0 ? this.unitRhombuses[snap.rhombus] : this.unitHex;
    const poly = scalePoly(verts, snap.center_x, snap.center_y, this.hexSize);
    g.poly(poly)
      .fill({ color, alpha: 0.24 })
      .stroke({ width: 2.2, color, alpha: 0.92 });
  }
}

/** Строит статические слои арены 1 раз при старте:
 * - `bgLayer` (в `world`, под туманом): сетка `100 px` и мягкие непересекающиеся заливки 3 колец;
 * - `borderLayer` (в `topWorld`, поверх тумана): контрастные двойные границы колец, `r_eq` и 4 подписи по часам. */
function buildArenaStaticLayers(arena: ArenaConfigView): { bgLayer: Container; borderLayer: Container } {
  const bgLayer = new Container();
  const r = arena.map_radius;

  // Отдельный буфер для квадратной сетки `100 px` внутри круга `map_radius`.
  const grid = new Graphics();
  const maxStep = Math.floor(r / GRID_STEP_PX) * GRID_STEP_PX;
  for (let x = -maxStep; x <= maxStep; x += GRID_STEP_PX) {
    const h = Math.sqrt(Math.max(0, r * r - x * x));
    grid.moveTo(x, -h).lineTo(x, h);
  }
  for (let y = -maxStep; y <= maxStep; y += GRID_STEP_PX) {
    const w = Math.sqrt(Math.max(0, r * r - y * y));
    grid.moveTo(-w, y).lineTo(w, y);
  }
  grid.stroke({ width: 1, color: 0x1a1d23, alpha: 1 });
  bgLayer.addChild(grid);

  // Непересекающиеся кольцевые заливки в отдельном Graphics: толстый stroke по среднему
  // радиусу вместо `.cut()` убирает earcut-триангуляцию на старых мобильных WebView.
  const ringFills = new Graphics();
  ringFills.circle(0, 0, arena.ring1_radius).fill({ color: 0x81c995, alpha: 0.065 });
  ringFills
    .circle(0, 0, (arena.ring1_radius + arena.ring2_radius) * 0.5)
    .stroke({ width: arena.ring2_radius - arena.ring1_radius, color: 0xbaa5e0, alpha: 0.045 });
  ringFills
    .circle(0, 0, (arena.ring2_radius + r) * 0.5)
    .stroke({ width: r - arena.ring2_radius, color: 0xc95b62, alpha: 0.03 });
  bgLayer.addChild(ringFills);

  const borderLayer = new Container();
  const border = new Graphics();
  // Кольцо 1 и Кольцо 2: мягкий ореол + плотный пунктир.
  border.circle(0, 0, arena.ring1_radius).stroke({ width: 15, color: 0x81c995, alpha: 0.11 });
  drawDashedCircle(border, 0, 0, arena.ring1_radius, 18, 10, 3.2, 0x81c995, 0.65);

  border.circle(0, 0, arena.ring2_radius).stroke({ width: 15, color: 0xbaa5e0, alpha: 0.11 });
  drawDashedCircle(border, 0, 0, arena.ring2_radius, 18, 10, 3.2, 0xbaa5e0, 0.65);

  drawDashedCircle(border, 0, 0, arena.r_eq, 12, 12, 2, 0xa8c7fa, 0.30);

  // Внешняя граница: мягкий внутренний ореол + основная контрастная линия.
  border.circle(0, 0, r - 8).stroke({ width: 16, color: 0xc95b62, alpha: 0.12 });
  border.circle(0, 0, r).stroke({ width: 5, color: 0xc95b62, alpha: 0.88 });
  borderLayer.addChild(border);

  // Статические подписи колец в 4 точках (12, 3, 6 и 9 часов), видимые в любой четверти карты.
  const labels: Array<[number, string]> = [
    [arena.ring1_radius, "Кольцо 1 · Старт (Ядро 1)"],
    [arena.ring2_radius, "Кольцо 2 · Мидгейм (Ядро 2)"],
    [arena.map_radius, "Кольцо 3 · Эндгейм (Ядро 3+ / Узлы)"],
  ];
  for (const [radius, text] of labels) {
    const labelDist = radius - 22;
    const positions: Array<[number, number, number, number]> = [
      [0, -labelDist, 0.5, 0], // 12 часов
      [labelDist, 0, 1, 0.5], // 3 часа
      [0, labelDist, 0.5, 1], // 6 часов
      [-labelDist, 0, 0, 0.5], // 9 часов
    ];
    for (const [lx, ly, ax, ay] of positions) {
      const t = new Text({
        text,
        style: { fontFamily: "system-ui, sans-serif", fontSize: 13, fill: 0xc2c7cf },
      });
      t.alpha = 0.70;
      t.anchor.set(ax, ay);
      t.position.set(lx, ly);
      borderLayer.addChild(t);
    }
  }
  return { bgLayer, borderLayer };
}

function buildTerritorySignature(
  o: BaseOverlayView,
  gridMode: number,
  refX: number,
  refY: number,
): string {
  // Хэш относительных координат устойчив к плавному движению базы, но сразу меняется при перестройке формы.
  let geomHash = 2166136261;
  for (let i = 0; i < o.hex_centers.length; i += 2) {
    geomHash = Math.imul(geomHash ^ Math.round(o.hex_centers[i] - refX), 16777619);
    geomHash = Math.imul(geomHash ^ Math.round(o.hex_centers[i + 1] - refY), 16777619);
  }
  for (let i = 0; i + 3 < o.node_links.length; i += 4) {
    geomHash = Math.imul(geomHash ^ Math.round(o.node_links[i] - refX), 16777619);
    geomHash = Math.imul(geomHash ^ Math.round(o.node_links[i + 1] - refY), 16777619);
    geomHash = Math.imul(geomHash ^ Math.round(o.node_links[i + 2] - refX), 16777619);
    geomHash = Math.imul(geomHash ^ Math.round(o.node_links[i + 3] - refY), 16777619);
  }
  let occupiedMask = "";
  if (o.is_mine && gridMode === 1) {
    for (let i = 0; i < o.occupied_flags.length; i += 1) {
      occupiedMask += o.occupied_flags[i] === 1 ? "1" : "0";
    }
  }
  return `${o.is_mine ? 1 : 0}:${o.color_id}:${o.is_mine ? gridMode : 0}:${o.hex_centers.length}:${o.node_links.length}:${o.perimeter_edges.length}:${geomHash >>> 0}:${occupiedMask}`;
}

function formatSigned(v: number): string {
  return v > 0 ? `+${v}` : `${v}`;
}

function makeBadgeText(fill: number): Text {
  const t = new Text({
    text: "",
    style: {
      fontFamily: "system-ui, sans-serif",
      fontSize: 11,
      fontWeight: "700",
      fill,
      stroke: { color: 0x0b0f17, width: 3 },
    },
  });
  t.anchor.set(0.5, 0.5);
  return t;
}

function createModeToastNode(): ModeToastNode {
  const wrap = new Container();
  wrap.visible = false;

  const bg = new Graphics();
  const titleText = new Text({
    text: "",
    style: {
      fontFamily: "Inter, system-ui, sans-serif",
      fontSize: 11,
      fontWeight: "600",
      fill: 0xe3e5e8,
    },
  });
  titleText.anchor.set(0, 0.5);

  // Компактная векторная молния энергии (масштаб ~8×11 px, центрирована по Y).
  const bolt = new Graphics();
  bolt
    .poly([
      4.5, -5.5,
      0.0, 0.8,
      3.4, 0.8,
      2.6, 5.5,
      8.0, -0.8,
      4.6, -0.8,
    ])
    .fill({ color: MODE_TOAST_ENERGY_COLOR });

  const costText = new Text({
    text: "",
    style: {
      fontFamily: "Inter, system-ui, sans-serif",
      fontSize: 11,
      fontWeight: "600",
      fill: MODE_TOAST_ENERGY_COLOR,
    },
  });
  costText.anchor.set(0, 0.5);

  wrap.addChild(bg, titleText, bolt, costText);
  return { wrap, bg, titleText, bolt, costText, sig: "" };
}
