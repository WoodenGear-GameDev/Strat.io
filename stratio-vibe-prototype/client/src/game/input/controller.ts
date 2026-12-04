import { encodeArmyCommand, encodeTeleportZone } from "../protocol.ts";
import { beaconExtRadius, type ClientGameState, type GestureState } from "../state/index.ts";
import type { WsTransport } from "../../transport/wsTransport.ts";
import { teleportReasonMessage } from "./actions.ts";
import { bindPointerEvents } from "./pointer.ts";

export interface CameraViewport {
  panBy(screenDx: number, screenDy: number): void;
  zoomAt(factor: number, screenX: number, screenY: number): void;
  screenToWorld(sx: number, sy: number): { x: number; y: number };
  getZonePosition(playerId: number): { x: number; y: number; radius: number } | undefined;
}

export interface InputCallbacks {
  onUiChange: () => void;
  onToast: (text: string, durationMs?: number) => void;
}

const CAMERA_PAN_KEYS = new Set([
  "KeyW",
  "KeyA",
  "KeyS",
  "KeyD",
  "ArrowUp",
  "ArrowDown",
  "ArrowLeft",
  "ArrowRight",
]);

export class InputController {
  gesture: GestureState = { kind: "idle" };
  pressedMoveKeys = new Set<string>();
  private resetHooks: Array<() => void> = [];

  registerResetHook(fn: () => void): void {
    this.resetHooks.push(fn);
  }

  constructor(
    public readonly canvas: HTMLCanvasElement,
    public readonly state: ClientGameState,
    public readonly renderer: CameraViewport,
    public readonly transport: WsTransport,
    public readonly callbacks: InputCallbacks,
  ) {
    this.bindKeyboard();
    bindPointerEvents(this);
  }

  private bindKeyboard(): void {
    window.addEventListener("keydown", (e) => {
      const tag = document.activeElement?.tagName;
      if (tag === "INPUT" || tag === "TEXTAREA") return;
      if (this.state.playerId === null) return;

      if (CAMERA_PAN_KEYS.has(e.code)) {
        e.preventDefault();
        this.pressedMoveKeys.add(e.code);
        return;
      }
      if (e.code === "Digit1") this.toggleBuild(1);
      else if (e.code === "Digit2") this.toggleBuild(2);
      else if (e.code === "Digit3") this.toggleBuild(3);
      else if (e.code === "Digit4") this.toggleBuild(5);
      else if (e.code === "Digit5") this.toggleBuild(6);
      else if (e.code === "Backquote" || e.code === "KeyQ") {
        e.preventDefault();
        this.selectSquad(0);
      } else if (e.code === "KeyE") {
        e.preventDefault();
        this.selectSquad(1);
      } else if (e.code === "Tab") {
        e.preventDefault();
        this.cycleSquad();
      } else if (e.code === "KeyU") this.toggleActionMode("upgrade");
      else if (e.code === "KeyR") this.toggleActionMode("repair");
      else if (e.code === "KeyX") this.toggleActionMode("sell");
      else if (e.code === "KeyT") this.toggleTeleportMode();
      else if (e.code === "Space") {
        e.preventDefault();
        this.centerOnActiveFocus();
      } else if (e.code === "Escape") {
        this.cancelModes();
      }
    });

    window.addEventListener("keyup", (e) => this.pressedMoveKeys.delete(e.code));
    window.addEventListener("blur", () => this.resetGestures());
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
    if (Math.hypot(wx - ownZone.x, wy - ownZone.y) <= ownZone.radius + 36) return true;
    for (const b of this.state.buildings.values()) {
      if (b.ownerId === this.state.playerId && b.kind === 5 && b.hp > 0) {
        if (Math.hypot(wx - (ownZone.x + b.relX), wy - (ownZone.y + b.relY)) <= beaconExtRadius(b.level, this.state.balance) + 28) {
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
    if (this.gesture.kind === "paint") this.gesture = { kind: "idle" };
    this.state.interaction =
      this.state.interaction.kind === "build" && this.state.interaction.buildKind === kind
        ? { kind: "command" }
        : { kind: "build", buildKind: kind };
    this.callbacks.onUiChange();
  }

  toggleActionMode(mode: "upgrade" | "repair" | "sell"): void {
    if (this.gesture.kind === "paint") this.gesture = { kind: "idle" };
    this.state.interaction =
      this.state.interaction.kind === "action" && this.state.interaction.action === mode
        ? { kind: "command" }
        : { kind: "action", action: mode };
    this.callbacks.onUiChange();
  }

  toggleTeleportMode(): void {
    if (this.state.interaction.kind === "teleport") {
      this.state.interaction = { kind: "command" };
      this.callbacks.onUiChange();
      return;
    }
    if (this.state.playerId !== null) {
      if (this.state.teleports.some((t) => t.ownerId === this.state.playerId)) {
        this.callbacks.onToast("Гиперпрыжок уже заряжается");
        return;
      }
      if (this.state.teleportCdSec > 0) {
        this.callbacks.onToast(`Гиперпрыжок на перезарядке (${Math.ceil(this.state.teleportCdSec)}с)`);
        return;
      }
    }
    if (this.gesture.kind === "paint") this.gesture = { kind: "idle" };
    this.state.interaction = { kind: "teleport", pendingTarget: null };
    this.callbacks.onUiChange();
  }

  cancelTeleportMode(): void {
    if (this.state.interaction.kind === "teleport") {
      this.state.interaction = { kind: "command" };
      this.callbacks.onUiChange();
    }
  }

  selectBuilding(id: number | null): void {
    if (id === null) {
      if (this.state.interaction.kind === "building_card") {
        this.state.interaction = { kind: "command" };
        this.callbacks.onUiChange();
      }
      return;
    }
    if (this.gesture.kind === "paint") this.gesture = { kind: "idle" };
    this.state.interaction = { kind: "building_card", buildingId: id };
    this.callbacks.onUiChange();
  }

  confirmPendingAction(): void {
    if (this.state.playerId === null) return;
    if (this.state.interaction.kind !== "teleport" || !this.state.interaction.pendingTarget) return;
    const { x, y } = this.state.interaction.pendingTarget;
    const check = this.state.validateTeleportTarget(x, y);
    if (!check.valid) {
      if (check.reason !== "energy") this.state.interaction = { kind: "teleport", pendingTarget: null };
      this.callbacks.onToast(teleportReasonMessage(check.reason));
      this.callbacks.onUiChange();
      return;
    }
    if (this.transport.send(encodeTeleportZone(x, y))) {
      this.state.attachPendingAction({ kind: "teleport", targetX: x, targetY: y });
    }
    this.state.interaction = { kind: "command" };
    this.state.focus = "base";
    this.state.baseMoveTarget = null;
    this.state.baseFocusBuildingId = null;
    this.state.camera = { kind: "follow_hq" };
    this.callbacks.onUiChange();
  }

  selectSquad(squadId: number): void {
    if (this.state.playerId === null || !this.state.hasDroneForces()) return;
    if (this.gesture.kind === "paint") this.gesture = { kind: "idle" };
    const ownZone =
      this.renderer.getZonePosition(this.state.playerId) ?? this.state.zones.get(this.state.playerId);
    if (squadId === 0) {
      this.state.focus = "base";
      this.state.interaction = { kind: "command" };
      if (ownZone) this.flyCameraTo(ownZone.x, ownZone.y, "follow_hq");
      else this.state.camera = { kind: "follow_hq" };
    } else {
      this.state.focus = "drones";
      this.state.interaction = { kind: "command" };
      const target = this.state.getDroneFocusTarget(1);
      if (target) {
        this.flyCameraTo(target.x, target.y, "follow_drones");
      } else if (ownZone) {
        this.flyCameraTo(ownZone.x, ownZone.y, "follow_hq");
      } else {
        this.state.camera = { kind: "follow_hq" };
      }
    }
    this.callbacks.onUiChange();
  }

  cycleSquad(): void {
    if (this.state.playerId === null || !this.state.hasDroneForces()) return;
    this.selectSquad(this.state.focus === "base" ? 1 : 0);
  }

  centerOnActiveFocus(): void {
    if (this.state.playerId === null) return;
    if (this.state.focus === "drones" && this.state.hasDroneForces()) {
      const focus = this.state.getDroneFocusTarget(1);
      if (focus) {
        this.flyCameraTo(focus.x, focus.y, "follow_drones");
        return;
      }
    }
    const ownZone =
      this.renderer.getZonePosition(this.state.playerId) ?? this.state.zones.get(this.state.playerId);
    if (ownZone) this.flyCameraTo(ownZone.x, ownZone.y, "follow_hq");
    else this.state.camera = { kind: "follow_hq" };
  }

  recallSquadHome(_squadId: number): void {
    if (this.state.playerId === null || !this.state.hasDroneForces()) return;
    const ownZone =
      this.renderer.getZonePosition(this.state.playerId) ?? this.state.zones.get(this.state.playerId);
    const baseX = ownZone?.x ?? 0;
    const baseY = ownZone?.y ?? 0;
    if (this.transport.send(encodeArmyCommand(1, 0, baseX, baseY))) {
      const now = performance.now();
      for (const u of this.state.units.values()) {
        if (u.ownerId === this.state.playerId && u.squad === 1) {
          this.state.unitMotion.startPrediction(u.id, this.state.nextCmdSeq, now);
        }
      }
    }
    this.state.droneOrder = null;
    this.state.focus = "base";
    this.state.interaction = { kind: "command" };
    if (ownZone) this.flyCameraTo(ownZone.x, ownZone.y, "follow_hq");
    else this.state.camera = { kind: "follow_hq" };
    this.callbacks.onToast("Дроны возвращаются на базу в режим патруля");
    this.callbacks.onUiChange();
  }

  toggleReinforce(_squadId: number): void {
    if (this.state.playerId === null || !this.state.hasDroneForces()) return;
    const next = this.state.reinforceSquad > 0 ? 0 : 1;
    this.state.reinforceSquad = next;
    this.transport.send(encodeArmyCommand(next, 2, 0, 0));
    this.callbacks.onToast(next > 0 ? "Автоподкрепление включено" : "Автоподкрепление выключено");
    this.callbacks.onUiChange();
  }

  cancelModes(): void {
    this.state.interaction = { kind: "command" };
    if (this.gesture.kind === "paint") this.gesture = { kind: "idle" };
    this.callbacks.onUiChange();
  }

  resetGestures(): void {
    this.gesture = { kind: "idle" };
    this.state.hasPointerHover = false;
    this.pressedMoveKeys.clear();
    for (const fn of this.resetHooks) fn();
  }
}
