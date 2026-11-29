import type { InputController } from "./controller.ts";

export function bindTouchEvents(ctrl: InputController): void {
  const touchPoints = new Map<number, { x: number; y: number }>();
  ctrl.registerResetHook(() => touchPoints.clear());

  ctrl.canvas.addEventListener(
    "touchstart",
    (e) => {
      e.preventDefault();
      ctrl.state.hasPointerHover = false;
      for (const t of Array.from(e.changedTouches)) {
        touchPoints.set(t.identifier, { x: t.clientX, y: t.clientY });
      }

      if (touchPoints.size === 1) {
        const [[pointerId, only]] = Array.from(touchPoints.entries());
        if (
          ctrl.state.playerId !== null &&
          ctrl.renderer.hitTestMinimap(only.x, only.y, ctrl.state.mapRadius)
        ) {
          ctrl.gesture = { kind: "minimap_scrub", pointerId };
          return;
        }
        const w = ctrl.renderer.screenToWorld(only.x, only.y);
        if (
          ctrl.state.playerId !== null &&
          (ctrl.state.buildKind !== null || ctrl.state.actionMode !== null) &&
          ctrl.isPointInBaseBuildArea(w.x, w.y)
        ) {
          ctrl.gesture = {
            kind: "touch_paint",
            pointerId,
            mode: ctrl.state.buildKind !== null ? "build" : "action",
            startX: only.x,
            startY: only.y,
            moved: false,
            lastSlotKey: "",
            lastBuildingId: -1,
          };
        } else {
          ctrl.gesture = {
            kind: "touch_pan",
            pointerId,
            startX: only.x,
            startY: only.y,
            lastX: only.x,
            lastY: only.y,
            moved: false,
          };
        }
      } else if (touchPoints.size === 2) {
        const [[id0, p0], [id1, p1]] = Array.from(touchPoints.entries());
        ctrl.gesture = {
          kind: "touch_pinch",
          ids: [id0, id1],
          prevDist: Math.hypot(p0.x - p1.x, p0.y - p1.y),
          prevMidX: (p0.x + p1.x) / 2,
          prevMidY: (p0.y + p1.y) / 2,
        };
      } else {
        ctrl.gesture = { kind: "touch_locked" };
      }
    },
    { passive: false },
  );

  ctrl.canvas.addEventListener(
    "touchmove",
    (e) => {
      e.preventDefault();
      const g = ctrl.gesture;
      if (g.kind === "touch_pan") {
        const t = Array.from(e.changedTouches).find((c) => c.identifier === g.pointerId);
        if (!t) return;
        touchPoints.set(t.identifier, { x: t.clientX, y: t.clientY });
        if (!g.moved && Math.hypot(t.clientX - g.startX, t.clientY - g.startY) > 10) {
          g.moved = true;
        }
        if (g.moved) {
          ctrl.panCamera(t.clientX - g.lastX, t.clientY - g.lastY);
        }
        g.lastX = t.clientX;
        g.lastY = t.clientY;
      } else if (g.kind === "touch_paint") {
        const t = Array.from(e.changedTouches).find((c) => c.identifier === g.pointerId);
        if (!t) return;
        touchPoints.set(t.identifier, { x: t.clientX, y: t.clientY });
        if (!g.moved && Math.hypot(t.clientX - g.startX, t.clientY - g.startY) > 10) {
          g.moved = true;
        }
        if (g.moved) {
          if (
            ctrl.state.playerId !== null &&
            (ctrl.state.buildKind !== null || ctrl.state.actionMode !== null)
          ) {
            const w = ctrl.renderer.screenToWorld(t.clientX, t.clientY);
            if (!ctrl.isPointInBaseBuildArea(w.x, w.y)) {
              ctrl.state.hasPointerHover = false;
              ctrl.gesture = { kind: "touch_locked" };
              return;
            }
            ctrl.state.hoverWorldX = w.x;
            ctrl.state.hoverWorldY = w.y;
            ctrl.state.hasPointerHover = true;
            ctrl.tryDragActionAtWorld(w.x, w.y, true);
          } else {
            ctrl.state.hasPointerHover = false;
            ctrl.gesture = { kind: "touch_locked" };
          }
        }
      } else if (g.kind === "touch_pinch") {
        ctrl.state.hasPointerHover = false;
        for (const t of Array.from(e.changedTouches)) {
          if (touchPoints.has(t.identifier)) {
            touchPoints.set(t.identifier, { x: t.clientX, y: t.clientY });
          }
        }
        const p0 = touchPoints.get(g.ids[0]);
        const p1 = touchPoints.get(g.ids[1]);
        if (!p0 || !p1) return;
        const midX = (p0.x + p1.x) / 2;
        const midY = (p0.y + p1.y) / 2;
        const dist = Math.hypot(p0.x - p1.x, p0.y - p1.y);
        ctrl.panCamera(midX - g.prevMidX, midY - g.prevMidY);
        if (g.prevDist > 0 && dist > 0) {
          ctrl.renderer.zoomAt(dist / g.prevDist, midX, midY);
        }
        g.prevDist = dist;
        g.prevMidX = midX;
        g.prevMidY = midY;
      }
    },
    { passive: false },
  );

  ctrl.canvas.addEventListener(
    "touchend",
    (e) => {
      e.preventDefault();
      const g = ctrl.gesture;
      let tapPoint: { x: number; y: number } | null = null;
      if (touchPoints.size === 1) {
        if ((g.kind === "touch_pan" || g.kind === "touch_paint") && !g.moved) {
          const t = Array.from(e.changedTouches).find((c) => c.identifier === g.pointerId);
          if (t) tapPoint = { x: t.clientX, y: t.clientY };
        } else if (g.kind === "minimap_scrub" && g.pointerId !== null) {
          const t = Array.from(e.changedTouches).find((c) => c.identifier === g.pointerId);
          if (t) tapPoint = { x: t.clientX, y: t.clientY };
        }
      }

      for (const t of Array.from(e.changedTouches)) {
        touchPoints.delete(t.identifier);
      }

      if (touchPoints.size === 0) {
        ctrl.gesture = { kind: "idle" };
        ctrl.state.hasPointerHover = false;
        if (tapPoint && ctrl.state.playerId !== null) {
          ctrl.handlePrimaryAction(tapPoint.x, tapPoint.y, true);
        }
      } else {
        ctrl.gesture = { kind: "touch_locked" };
      }
    },
    { passive: false },
  );

  ctrl.canvas.addEventListener("touchcancel", () => {
    ctrl.resetGestures();
  });
}
