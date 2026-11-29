import { encodeArmyCommand, encodeTeleportZone } from "../protocol.ts";
import { beaconExtRadius, type ClientGameState } from "../state.ts";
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
  flyTo(wx: number, wy: number): void;
  resumeFollow(): void;
  screenToWorld(sx: number, sy: number): { x: number; y: number };
  hitTestMinimap(sx: number, sy: number, mapRadius: number): { x: number; y: number } | null;
  getZonePosition(playerId: number): { x: number; y: number; radius: number } | undefined;
}

export interface InputCallbacks {
  onUiChange: () => void;
  onToast: (text: string, durationMs?: number) => void;
}

export class InputController {
  dragPainting = false;
  touchPainting = false;
  lastPaintedSlotKey: string | null = null;
  lastActedBuildingId: number | null = null;
  pressedMoveKeys = new Set<string>();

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
    this.renderer.panBy((-mx / len) * speed * dt, (-my / len) * speed * dt);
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
    this.state.actionMode = null;
    this.state.rallySelectMode = false;
    this.state.teleportSelectMode = false;
    this.state.pendingTeleport = null;
    this.state.selectedBuildingId = null;
    this.lastPaintedSlotKey = null;
    this.lastActedBuildingId = null;
    this.state.buildKind = this.state.buildKind === kind ? null : kind;
    this.callbacks.onUiChange();
  }

  toggleActionMode(mode: "upgrade" | "repair" | "sell"): void {
    this.state.buildKind = null;
    this.state.rallySelectMode = false;
    this.state.teleportSelectMode = false;
    this.state.pendingTeleport = null;
    this.state.selectedBuildingId = null;
    this.lastPaintedSlotKey = null;
    this.lastActedBuildingId = null;
    this.state.actionMode = this.state.actionMode === mode ? null : mode;
    this.callbacks.onUiChange();
  }

  toggleRallyMode(): void {
    this.state.buildKind = null;
    this.state.actionMode = null;
    this.state.teleportSelectMode = false;
    this.state.pendingTeleport = null;
    this.state.selectedBuildingId = null;
    this.state.rallySelectMode = !this.state.rallySelectMode;
    this.callbacks.onUiChange();
  }

  toggleTeleportMode(): void {
    this.state.buildKind = null;
    this.state.actionMode = null;
    this.state.rallySelectMode = false;
    this.state.pendingTeleport = null;
    this.state.selectedBuildingId = null;
    this.state.teleportSelectMode = !this.state.teleportSelectMode;
    if (this.state.teleportSelectMode) {
      if (this.state.getDroneFocusTarget(1, false) !== null) {
        this.state.cameraAnchor = "drones";
      } else {
        this.callbacks.onToast("Нет дронов — отправьте дронов для выбора дальнего места");
      }
    }
    this.callbacks.onUiChange();
  }

  confirmPendingAction(): void {
    if (this.state.playerId === null) return;
    if (this.state.pendingTeleport && this.state.teleportSelectMode) {
      const { x, y } = this.state.pendingTeleport;
      if (!this.state.hasVisionAt(x, y)) {
        this.state.pendingTeleport = null;
        this.callbacks.onToast("Гиперпрыжок возможен только в зоне взора дронов или базы");
        this.callbacks.onUiChange();
        return;
      }
      this.transport.send(encodeTeleportZone(x, y));
      this.state.pendingTeleport = null;
      this.state.teleportSelectMode = false;
      this.state.cameraAnchor = "hq";
      this.callbacks.onUiChange();
    }
  }

  selectSquad(squadId: number): void {
    if (this.state.playerId === null) return;
    this.state.droneFreezeHold = null;
    this.state.buildKind = null;
    this.state.actionMode = null;
    this.state.teleportSelectMode = false;
    this.state.pendingTeleport = null;
    const ownZone =
      this.renderer.getZonePosition(this.state.playerId) ?? this.state.zones.get(this.state.playerId);
    if (squadId === 0) {
      this.state.activeSquad = 0;
      this.state.lastSquadCentroid = null;
      this.state.lastSquadCentroidSquad = 0;
      this.state.cameraAnchor = "hq";
      this.state.rallySelectMode = false;
      this.renderer.resumeFollow();
      if (ownZone) this.renderer.flyTo(ownZone.x, ownZone.y);
    } else {
      if (this.state.activeSquad !== 1) {
        this.state.lastSquadCentroid = null;
        this.state.lastSquadCentroidSquad = 0;
      }
      this.state.activeSquad = 1;
      this.state.cameraAnchor = "drones";
      this.state.rallySelectMode = true;
      this.renderer.resumeFollow();
      const focus = this.state.getDroneFocusTarget(1, false);
      if (focus) {
        this.renderer.flyTo(focus.x, focus.y);
      } else if (ownZone) {
        this.renderer.flyTo(ownZone.x, ownZone.y);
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
    this.renderer.resumeFollow();
    if (this.state.cameraAnchor === "drones") {
      const focus = this.state.getDroneFocusTarget(1, false);
      if (focus) {
        this.renderer.flyTo(focus.x, focus.y);
        return;
      }
    }
    const ownZone =
      this.renderer.getZonePosition(this.state.playerId) ?? this.state.zones.get(this.state.playerId);
    if (ownZone) this.renderer.flyTo(ownZone.x, ownZone.y);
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
    this.state.pendingNewSquadTarget = null;
    this.state.pendingNewSquadPrevIds = null;
    this.state.armyMode = 0;
    this.state.droneFreezeHold = null;
    this.state.activeSquad = 0;
    this.state.lastSquadCentroid = null;
    this.state.lastSquadCentroidSquad = 0;
    this.state.cameraAnchor = "hq";
    this.state.rallySelectMode = false;
    this.renderer.resumeFollow();
    if (ownZone) this.renderer.flyTo(ownZone.x, ownZone.y);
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
    this.state.buildKind = null;
    this.state.actionMode = null;
    this.state.rallySelectMode = false;
    this.state.teleportSelectMode = false;
    this.state.pendingTeleport = null;
    this.state.selectedBuildingId = null;
    this.dragPainting = false;
    this.touchPainting = false;
    this.lastPaintedSlotKey = null;
    this.lastActedBuildingId = null;
    this.callbacks.onUiChange();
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
