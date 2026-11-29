import { encodeArmyCommand, encodeTeleportZone } from "../protocol.ts";
import { beaconExtRadius, type ClientGameState, type GestureState } from "../state.ts";
import type { Transport } from "../../transport/transport.ts";
import {
  handlePrimaryAction as runPrimaryAction,
  issueBaseOrderAtWorld,
  issueSquadOrder,
  tryActionOnBuildingAtWorld,
  tryPaintBuildAtWorld,
} from "./actions.ts";
import { bindKeyboardEvents } from "./keyboard.ts";
import { bindPointerEvents } from "./pointer.ts";
import { bindTouchEvents } from "./touch.ts";

export interface CameraViewport {
  panBy(screenDx: number, screenDy: number): void;
  zoomAt(factor: number, screenX: number, screenY: number): void;
  screenToWorld(sx: number, sy: number): { x: number; y: number };
  hitTestMinimap(sx: number, sy: number, mapRadius: number): { x: number; y: number } | null;
  getZonePosition(playerId: number): { x: number; y: number; radius: number } | undefined;
}

export interface InputCallbacks {
  onUiChange: () => void;
  onToast: (text: string, durationMs?: number) => void;
}

export class InputController {
  gesture: GestureState = { kind: "idle" };
  pressedMoveKeys = new Set<string>();
  private resetHooks: Array<() => void> = [];

  registerResetHook(fn: () => void): void {
    this.resetHooks.push(fn);
  }

  getLastPaintedSlotKey(): string | null {
    if (this.gesture.kind === "mouse_paint" || this.gesture.kind === "touch_paint") {
      return this.gesture.lastSlotKey || null;
    }
    return null;
  }

  setLastPaintedSlotKey(slotKey: string): void {
    if (this.gesture.kind === "mouse_paint" || this.gesture.kind === "touch_paint") {
      this.gesture.lastSlotKey = slotKey;
    }
  }

  getLastActedBuildingId(): number | null {
    if (this.gesture.kind === "mouse_paint" || this.gesture.kind === "touch_paint") {
      return this.gesture.lastBuildingId >= 0 ? this.gesture.lastBuildingId : null;
    }
    return null;
  }

  setLastActedBuildingId(id: number): void {
    if (this.gesture.kind === "mouse_paint" || this.gesture.kind === "touch_paint") {
      this.gesture.lastBuildingId = id;
    }
  }

  constructor(
    public readonly canvas: HTMLCanvasElement,
    public readonly state: ClientGameState,
    public readonly renderer: CameraViewport,
    public readonly transport: Transport,
    public readonly callbacks: InputCallbacks,
  ) {
    bindKeyboardEvents(this);
    bindPointerEvents(this);
    bindTouchEvents(this);
  }

  panCamera(screenDx: number, screenDy: number): void {
    this.state.camera = { kind: "free_pan" };
    this.renderer.panBy(screenDx, screenDy);
  }

  flyCameraTo(wx: number, wy: number, next: "follow_hq" | "follow_drones" | "free_pan"): void {
    this.state.camera = { kind: "fly_to", targetX: wx, targetY: wy, next };
  }

  step(dt: number): void {
    if (this.state.playerId === null || this.pressedMoveKeys.size === 0) return;
    const mx =
      (this.pressedMoveKeys.has("KeyD") || this.pressedMoveKeys.has("ArrowRight") ? 1 : 0) -
      (this.pressedMoveKeys.has("KeyA") || this.pressedMoveKeys.has("ArrowLeft") ? 1 : 0);
    const my =
      (this.pressedMoveKeys.has("KeyS") || this.pressedMoveKeys.has("ArrowDown") ? 1 : 0) -
      (this.pressedMoveKeys.has("KeyW") || this.pressedMoveKeys.has("ArrowUp") ? 1 : 0);
    if (mx === 0 && my === 0) return;
    const len = Math.hypot(mx, my);
    const speed = this.state.balance.world.camera_wasd_speed ?? 650;
    this.panCamera((-mx / len) * speed * dt, (-my / len) * speed * dt);
  }

  isPointInBaseBuildArea(wx: number, wy: number): boolean {
    if (this.state.playerId === null) return false;
    const ownZone = this.renderer.getZonePosition(this.state.playerId) ?? this.state.zones.get(this.state.playerId);
    if (!ownZone) return false;
    if (Math.hypot(wx - ownZone.x, wy - ownZone.y) <= ownZone.radius + 36) {
      return true;
    }
    for (const b of this.state.buildings.values()) {
      if (b.ownerId === this.state.playerId && b.kind === 5 && b.hp > 0) {
        const bx = ownZone.x + b.relX;
        const by = ownZone.y + b.relY;
        if (Math.hypot(wx - bx, wy - by) <= beaconExtRadius(b.level, this.state.balance) + 28) {
          return true;
        }
      }
    }
    return false;
  }

  toggleBuild(kind: number): void {
    if (kind === 5 && this.state.getHqLevel() < 3) {
      this.callbacks.onToast("Узел доступен с Ядра Ур. 3");
      return;
    }
    const prevTouchTarget = this.state.touchCommandTarget;
    this.resetStrokeTracking();
    if (this.state.interaction.kind === "build" && this.state.interaction.buildKind === kind) {
      this.state.interaction = { kind: "command", touchTarget: prevTouchTarget };
    } else {
      this.state.interaction = { kind: "build", buildKind: kind, prevTouchTarget };
    }
    this.callbacks.onUiChange();
  }

  toggleActionMode(mode: "upgrade" | "repair" | "sell"): void {
    const prevTouchTarget = this.state.touchCommandTarget;
    this.resetStrokeTracking();
    if (this.state.interaction.kind === "action" && this.state.interaction.action === mode) {
      this.state.interaction = { kind: "command", touchTarget: prevTouchTarget };
    } else {
      this.state.interaction = { kind: "action", action: mode, prevTouchTarget };
    }
    this.callbacks.onUiChange();
  }

  toggleTeleportMode(): void {
    if (this.state.interaction.kind === "teleport") {
      this.state.interaction = {
        kind: "command",
        touchTarget: this.state.interaction.prevTouchTarget,
      };
      this.callbacks.onUiChange();
      return;
    }
    if (this.state.playerId !== null) {
      const ownTp = this.state.teleports.find((t) => t.ownerId === this.state.playerId);
      if (ownTp) {
        this.callbacks.onToast("Гиперпрыжок уже заряжается");
        return;
      }
      if (this.state.teleportCdSec > 0) {
        this.callbacks.onToast(
          `Гиперпрыжок на перезарядке (${Math.ceil(this.state.teleportCdSec)}с)`,
        );
        return;
      }
    }
    const prevTouchTarget = this.state.touchCommandTarget;
    this.resetStrokeTracking();
    this.state.interaction = { kind: "teleport", pendingTarget: null, prevTouchTarget };
    const focus = this.state.getDroneFocusTarget(1, false);
    if (focus !== null) {
      if (this.state.camera.kind !== "free_pan") {
        this.flyCameraTo(focus.x, focus.y, "follow_drones");
      }
    } else {
      this.callbacks.onToast("Нет дронов — отправьте дронов для выбора дальнего места");
    }
    this.callbacks.onUiChange();
  }

  cancelTeleportMode(): void {
    if (this.state.interaction.kind === "teleport") {
      this.state.interaction = {
        kind: "command",
        touchTarget: this.state.interaction.prevTouchTarget,
      };
      this.callbacks.onUiChange();
    }
  }

  selectBuilding(id: number | null): void {
    const prevTouchTarget = this.state.touchCommandTarget;
    if (id === null) {
      if (this.state.interaction.kind === "building_card") {
        this.state.interaction = { kind: "command", touchTarget: prevTouchTarget };
        this.callbacks.onUiChange();
      }
      return;
    }
    this.resetStrokeTracking();
    this.state.interaction = { kind: "building_card", buildingId: id, prevTouchTarget };
    this.callbacks.onUiChange();
  }

  confirmPendingAction(): void {
    if (this.state.playerId === null) return;
    if (this.state.interaction.kind !== "teleport" || !this.state.interaction.pendingTarget) return;
    const { x, y } = this.state.interaction.pendingTarget;
    if (!this.state.hasVisionAt(x, y)) {
      this.state.interaction = { ...this.state.interaction, pendingTarget: null };
      this.callbacks.onToast("Гиперпрыжок возможен только в зоне взора дронов или базы");
      this.callbacks.onUiChange();
      return;
    }
    const ownZone = this.state.zones.get(this.state.playerId);
    if (ownZone) {
      const minR = this.state.minRadiusForHq(this.state.getHqLevel(), ownZone.radius);
      if (Math.hypot(x, y) < minR) {
        this.state.interaction = { ...this.state.interaction, pendingTarget: null };
        this.callbacks.onToast("Гиперпрыжок внутрь младшего кольца запрещён");
        this.callbacks.onUiChange();
        return;
      }
    }
    this.transport.send(encodeTeleportZone(x, y));
    this.state.interaction = { kind: "command", touchTarget: "base" };
    this.state.activeSquad = 0;
    this.state.droneFreezeHold = null;
    this.state.baseMoveTarget = null;
    this.state.baseFocusBuildingId = null;
    this.state.camera = { kind: "follow_hq" };
    this.callbacks.onUiChange();
  }

  selectSquad(squadId: number): void {
    if (this.state.playerId === null) return;
    this.state.droneFreezeHold = null;
    this.resetStrokeTracking();
    const ownZone =
      this.renderer.getZonePosition(this.state.playerId) ?? this.state.zones.get(this.state.playerId);
    if (squadId === 0) {
      this.state.activeSquad = 0;
      this.state.lastSquadCentroid = null;
      this.state.lastSquadCentroidSquad = 0;
      this.state.interaction = { kind: "command", touchTarget: "base" };
      if (ownZone) {
        this.flyCameraTo(ownZone.x, ownZone.y, "follow_hq");
      } else {
        this.state.camera = { kind: "follow_hq" };
      }
    } else {
      if (this.state.activeSquad !== 1) {
        this.state.lastSquadCentroid = null;
        this.state.lastSquadCentroidSquad = 0;
      }
      this.state.activeSquad = 1;
      this.state.interaction = { kind: "command", touchTarget: "drones" };
      const focus = this.state.getDroneFocusTarget(1, false);
      if (focus) {
        this.flyCameraTo(focus.x, focus.y, "follow_drones");
      } else if (ownZone) {
        this.flyCameraTo(ownZone.x, ownZone.y, "follow_drones");
      } else {
        this.state.camera = { kind: "follow_drones" };
      }
    }
    this.callbacks.onUiChange();
  }

  cycleSquad(_dir: 1 | -1 = 1): void {
    if (this.state.playerId === null) return;
    this.selectSquad(this.state.cameraAnchor === "hq" ? 1 : 0);
  }

  centerOnActiveFocus(): void {
    if (this.state.playerId === null) return;
    if (this.state.cameraAnchor === "drones" || this.state.touchCommandTarget === "drones") {
      const focus = this.state.getDroneFocusTarget(1, false);
      if (focus) {
        this.flyCameraTo(focus.x, focus.y, "follow_drones");
        return;
      }
    }
    const ownZone =
      this.renderer.getZonePosition(this.state.playerId) ?? this.state.zones.get(this.state.playerId);
    if (ownZone) {
      this.flyCameraTo(ownZone.x, ownZone.y, "follow_hq");
    } else {
      this.state.camera = { kind: "follow_hq" };
    }
  }

  centerOnBase(): void {
    this.selectSquad(0);
  }

  recallSquadHome(_squadId: number): void {
    if (this.state.playerId === null) return;
    const ownZone =
      this.renderer.getZonePosition(this.state.playerId) ?? this.state.zones.get(this.state.playerId);
    const baseX = ownZone?.x ?? 0;
    const baseY = ownZone?.y ?? 0;
    this.transport.send(encodeArmyCommand(1, 0, baseX, baseY));
    this.state.squadOrders.clear();
    this.state.armyMode = 0;
    this.state.droneFreezeHold = null;
    this.state.activeSquad = 0;
    this.state.lastSquadCentroid = null;
    this.state.lastSquadCentroidSquad = 0;
    this.state.interaction = { kind: "command", touchTarget: "base" };
    if (ownZone) {
      this.flyCameraTo(ownZone.x, ownZone.y, "follow_hq");
    } else {
      this.state.camera = { kind: "follow_hq" };
    }
    this.callbacks.onToast("Дроны возвращаются на базу в режим патруля");
    this.callbacks.onUiChange();
  }

  toggleReinforce(_squadId: number): void {
    if (this.state.playerId === null) return;
    const next = this.state.reinforceSquad > 0 ? 0 : 1;
    this.state.reinforceSquad = next;
    this.transport.send(encodeArmyCommand(next, 2, 0, 0));
    this.callbacks.onToast(
      next > 0 ? "Автоподкрепление включено" : "Автоподкрепление выключено",
    );
    this.callbacks.onUiChange();
  }

  cancelModes(): void {
    this.state.interaction = { kind: "command", touchTarget: this.state.touchCommandTarget };
    this.resetStrokeTracking();
    this.callbacks.onUiChange();
  }

  resetStrokeTracking(): void {
    if (this.gesture.kind === "mouse_paint" || this.gesture.kind === "touch_paint") {
      this.gesture = { kind: "idle" };
    }
  }

  resetGestures(): void {
    this.gesture = { kind: "idle" };
    this.state.hasPointerHover = false;
    this.pressedMoveKeys.clear();
    for (const fn of this.resetHooks) fn();
  }

  tryDragActionAtWorld(wx: number, wy: number, isTouch: boolean): void {
    if (this.state.actionMode !== null) {
      tryActionOnBuildingAtWorld(this, wx, wy, isTouch, false);
    } else if (this.state.buildKind !== null) {
      tryPaintBuildAtWorld(this, wx, wy, false);
    }
  }

  handlePrimaryAction(screenX: number, screenY: number, isTouch: boolean): boolean {
    return runPrimaryAction(this, screenX, screenY, isTouch);
  }

  sendRally(screenX: number, screenY: number): void {
    const w = this.renderer.screenToWorld(screenX, screenY);
    issueSquadOrder(this, w.x, w.y, false);
    this.callbacks.onUiChange();
  }

  issueBaseOrder(screenX: number, screenY: number): void {
    const w = this.renderer.screenToWorld(screenX, screenY);
    issueBaseOrderAtWorld(this, w.x, w.y, false);
    this.callbacks.onUiChange();
  }
}
