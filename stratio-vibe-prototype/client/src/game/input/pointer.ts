import {
  handlePrimaryAction,
  issueBaseOrderAtWorld,
  tryDragActionAtWorld,
} from "./actions.ts";
import type { InputController } from "./controller.ts";

export function bindPointerEvents(ctrl: InputController): void {
  const activeTouches = new Map<number, { x: number; y: number }>();
  ctrl.registerResetHook(() => activeTouches.clear());

  ctrl.canvas.addEventListener("contextmenu", (e) => e.preventDefault());

  ctrl.canvas.addEventListener("pointerdown", (e) => {
    if (ctrl.state.playerId === null) return;
    const isTouch = e.pointerType !== "mouse";
    if (isTouch) {
      e.preventDefault();
      ctrl.state.hasPointerHover = false;
      activeTouches.set(e.pointerId, { x: e.clientX, y: e.clientY });
      if (activeTouches.size === 2) {
        const [[id0, p0], [id1, p1]] = Array.from(activeTouches.entries());
        ctrl.gesture = {
          kind: "pinch",
          ids: [id0, id1],
          prevDist: Math.hypot(p0.x - p1.x, p0.y - p1.y),
          prevMidX: (p0.x + p1.x) / 2,
          prevMidY: (p0.y + p1.y) / 2,
        };
        return;
      }
      if (activeTouches.size > 2) {
        ctrl.gesture = { kind: "locked" };
        return;
      }
    } else if (e.button === 1) {
      e.preventDefault();
      ctrl.gesture = {
        kind: "pan",
        pointerId: e.pointerId,
        button: 1,
        isTouch: false,
        startX: e.clientX,
        startY: e.clientY,
        lastX: e.clientX,
        lastY: e.clientY,
        moved: true,
      };
      return;
    } else if (e.button === 2) {
      if (ctrl.state.interaction.kind !== "command") {
        ctrl.cancelModes();
      } else {
        const w = ctrl.renderer.screenToWorld(e.clientX, e.clientY);
        issueBaseOrderAtWorld(ctrl, w.x, w.y, false);
        ctrl.callbacks.onUiChange();
      }
      return;
    } else if (e.button !== 0) {
      return;
    }

    const w = ctrl.renderer.screenToWorld(e.clientX, e.clientY);
    const inBuildArea = ctrl.isPointInBaseBuildArea(w.x, w.y);
    if (
      inBuildArea &&
      (ctrl.state.interaction.kind === "build" || ctrl.state.interaction.kind === "action")
    ) {
      ctrl.gesture = {
        kind: "paint",
        pointerId: e.pointerId,
        isTouch,
        startX: e.clientX,
        startY: e.clientY,
        moved: false,
        lastSlotKey: "",
        lastBuildingId: -1,
      };
      if (!isTouch && !handlePrimaryAction(ctrl, e.clientX, e.clientY, false) && ctrl.gesture.kind === "paint") {
        ctrl.gesture = { kind: "idle" };
      }
    } else {
      ctrl.gesture = {
        kind: "pan",
        pointerId: e.pointerId,
        button: e.button,
        isTouch,
        startX: e.clientX,
        startY: e.clientY,
        lastX: e.clientX,
        lastY: e.clientY,
        moved: false,
      };
    }
  });

  ctrl.canvas.addEventListener("pointermove", (e) => {
    const isTouch = e.pointerType !== "mouse";
    if (isTouch) {
      if (activeTouches.has(e.pointerId)) {
        activeTouches.set(e.pointerId, { x: e.clientX, y: e.clientY });
      }
    } else {
      const w = ctrl.renderer.screenToWorld(e.clientX, e.clientY);
      ctrl.state.hoverWorldX = w.x;
      ctrl.state.hoverWorldY = w.y;
      ctrl.state.hasPointerHover = true;
    }

    const g = ctrl.gesture;
    if (g.kind === "pinch") {
      const p0 = activeTouches.get(g.ids[0]);
      const p1 = activeTouches.get(g.ids[1]);
      if (!p0 || !p1) return;
      const midX = (p0.x + p1.x) / 2;
      const midY = (p0.y + p1.y) / 2;
      const dist = Math.hypot(p0.x - p1.x, p0.y - p1.y);
      ctrl.panCamera(midX - g.prevMidX, midY - g.prevMidY);
      if (g.prevDist > 0 && dist > 0) ctrl.renderer.zoomAt(dist / g.prevDist, midX, midY);
      g.prevDist = dist;
      g.prevMidX = midX;
      g.prevMidY = midY;
      return;
    }

    if (g.kind === "pan" && g.pointerId === e.pointerId) {
      const threshold = g.isTouch ? 10 : 6;
      if (!g.moved && Math.hypot(e.clientX - g.startX, e.clientY - g.startY) > threshold) {
        g.moved = true;
      }
      if (g.moved) ctrl.panCamera(e.clientX - g.lastX, e.clientY - g.lastY);
      g.lastX = e.clientX;
      g.lastY = e.clientY;
      return;
    }

    if (g.kind === "paint" && g.pointerId === e.pointerId && ctrl.state.playerId !== null) {
      if (g.isTouch && !g.moved) {
        if (Math.hypot(e.clientX - g.startX, e.clientY - g.startY) <= 10) return;
        g.moved = true;
      }
      if (ctrl.state.interaction.kind !== "build" && ctrl.state.interaction.kind !== "action") {
        if (g.isTouch) {
          ctrl.state.hasPointerHover = false;
          ctrl.gesture = { kind: "locked" };
        }
        return;
      }
      const w = ctrl.renderer.screenToWorld(e.clientX, e.clientY);
      if (g.isTouch && !ctrl.isPointInBaseBuildArea(w.x, w.y)) {
        ctrl.state.hasPointerHover = false;
        ctrl.gesture = { kind: "locked" };
        return;
      }
      ctrl.state.hoverWorldX = w.x;
      ctrl.state.hoverWorldY = w.y;
      ctrl.state.hasPointerHover = true;
      tryDragActionAtWorld(ctrl, w.x, w.y, g.isTouch);
    }
  });

  ctrl.canvas.addEventListener("pointerleave", (e) => {
    if (e.pointerType === "mouse") ctrl.state.hasPointerHover = false;
  });

  window.addEventListener("pointerup", (e) => {
    const isTouch = e.pointerType !== "mouse";
    const wasSingleTouch = isTouch ? activeTouches.size === 1 : true;
    if (isTouch) activeTouches.delete(e.pointerId);

    const g = ctrl.gesture;
    if (isTouch && activeTouches.size > 0) {
      ctrl.gesture = { kind: "locked" };
      ctrl.state.hasPointerHover = false;
      return;
    }
    if (g.kind === "idle" || (g.kind !== "pinch" && g.kind !== "locked" && g.pointerId !== e.pointerId)) {
      if (isTouch && activeTouches.size === 0) ctrl.gesture = { kind: "idle" };
      return;
    }

    ctrl.gesture = { kind: "idle" };
    if (isTouch) ctrl.state.hasPointerHover = false;
    if (ctrl.state.playerId === null) return;

    if (
      wasSingleTouch &&
      ((g.kind === "pan" && (g.isTouch || g.button === 0) && !g.moved) ||
        (g.kind === "paint" && g.isTouch && !g.moved))
    ) {
      handlePrimaryAction(ctrl, e.clientX, e.clientY, g.isTouch);
    }
  });

  window.addEventListener("pointercancel", () => ctrl.resetGestures());

  ctrl.canvas.addEventListener(
    "wheel",
    (e) => {
      e.preventDefault();
      ctrl.renderer.zoomAt(e.deltaY < 0 ? 1.1 : 0.9, e.clientX, e.clientY);
    },
    { passive: false },
  );
}
