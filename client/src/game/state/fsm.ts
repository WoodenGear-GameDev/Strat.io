import type { Point2D } from "../hex.ts";

export type AppScreenState =
  | { kind: "lobby"; reason: "initial" | "gameover" | "disconnected"; conn: "idle" | "connecting" }
  | { kind: "playing" }
  | { kind: "gameover" };

export type CommandTarget = "drones" | "base";

export interface DroneOrder {
  x: number;
  y: number;
  focusBuildingId?: number;
}

export type InteractionMode =
  | { kind: "command" }
  | { kind: "build"; buildKind: number }
  | { kind: "action"; action: "upgrade" | "repair" | "sell" }
  | { kind: "teleport"; pendingTarget: { x: number; y: number } | null }
  | { kind: "building_card"; buildingId: number };

export type GestureState =
  | { kind: "idle" }
  | {
      kind: "pan";
      pointerId: number;
      button: number;
      isTouch: boolean;
      startX: number;
      startY: number;
      lastX: number;
      lastY: number;
      moved: boolean;
    }
  | {
      kind: "paint";
      pointerId: number;
      isTouch: boolean;
      startX: number;
      startY: number;
      moved: boolean;
      lastSlotKey: string;
      lastBuildingId: number;
    }
  | {
      kind: "pinch";
      ids: [number, number];
      prevDist: number;
      prevMidX: number;
      prevMidY: number;
    }
  | { kind: "locked" };

export type CameraMode =
  | { kind: "follow_hq" }
  | { kind: "follow_drones" }
  | { kind: "fly_to"; targetX: number; targetY: number; next: "follow_hq" | "follow_drones" | "free_pan" }
  | { kind: "free_pan" }
  | { kind: "follow_transfer" };

export interface VisualEffect {
  x: number;
  y: number;
  radius: number;
  maxRadius: number;
  color: string;
  alpha: number;
  lineWidth?: number;
  fill?: string;
  speed?: number;
  decay?: number;
  overFog?: boolean;
}

export interface VisionCircle {
  x: number;
  y: number;
  r: number;
}

export interface MinimapFlash {
  x: number;
  y: number;
  startMs: number;
  untilMs: number;
}

export interface BuildPreview {
  isLarge: boolean;
  centerRel: Point2D;
  rhombusVerts: [Point2D, Point2D, Point2D, Point2D] | null;
  insideTerritory: boolean;
  overlapsExisting: boolean;
  footprintValid: boolean;
  withinLimit: boolean;
  affordable: boolean;
  valid: boolean;
}

export interface TeleportValidation {
  valid: boolean;
  cost: number;
  inVision: boolean;
  reason?: "vision" | "min_ring" | "bounds" | "energy" | "clearance";
}
