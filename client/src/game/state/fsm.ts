export type AppScreenState =
  | { kind: "lobby"; reason: "initial" | "gameover" | "disconnected"; conn: "idle" | "connecting" }
  | { kind: "playing" }
  | { kind: "gameover" };

export type CommandTarget = "drones" | "base";

export type InteractionMode =
  | { kind: "command"; touchTarget: CommandTarget }
  | { kind: "build"; buildKind: number; prevTouchTarget: CommandTarget }
  | { kind: "action"; action: "upgrade" | "repair" | "sell"; prevTouchTarget: CommandTarget }
  | {
      kind: "teleport";
      pendingTarget: { x: number; y: number } | null;
      prevTouchTarget: CommandTarget;
    }
  | { kind: "building_card"; buildingId: number; prevTouchTarget: CommandTarget };

export type GestureState =
  | { kind: "idle" }
  | {
      kind: "mouse_pan";
      button: 0 | 1;
      startX: number;
      startY: number;
      lastX: number;
      lastY: number;
      moved: boolean;
    }
  | { kind: "mouse_paint"; mode: "build" | "action"; lastSlotKey: string; lastBuildingId: number }
  | {
      kind: "touch_pan";
      pointerId: number;
      startX: number;
      startY: number;
      lastX: number;
      lastY: number;
      moved: boolean;
    }
  | {
      kind: "touch_paint";
      pointerId: number;
      mode: "build" | "action";
      startX: number;
      startY: number;
      moved: boolean;
      lastSlotKey: string;
      lastBuildingId: number;
    }
  | {
      kind: "touch_pinch";
      ids: [number, number];
      prevDist: number;
      prevMidX: number;
      prevMidY: number;
    }
  | { kind: "touch_locked" }
  | { kind: "minimap_scrub"; pointerId: number | null };

export type CameraMode =
  | { kind: "follow_hq" }
  | { kind: "follow_drones" }
  | { kind: "fly_to"; targetX: number; targetY: number; next: "follow_hq" | "follow_drones" | "free_pan" }
  | { kind: "free_pan" }
  | { kind: "follow_transfer" };
