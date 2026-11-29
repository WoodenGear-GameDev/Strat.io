import type { InputController } from "./controller.ts";

export function bindPointerEvents(ctrl: InputController): void {
  ctrl.canvas.addEventListener("contextmenu", (e) => e.preventDefault());

  ctrl.canvas.addEventListener("mousemove", (e) => {
    const w = ctrl.renderer.screenToWorld(e.clientX, e.clientY);
    ctrl.state.hoverWorldX = w.x;
    ctrl.state.hoverWorldY = w.y;
    ctrl.state.hasPointerHover = true;

    const g = ctrl.gesture;
    if (g.kind === "mouse_pan") {
      const dx = e.clientX - g.lastX;
      const dy = e.clientY - g.lastY;
      if (!g.moved && Math.hypot(e.clientX - g.startX, e.clientY - g.startY) > 6) {
        g.moved = true;
      }
      if (g.moved) {
        ctrl.panCamera(dx, dy);
      }
      g.lastX = e.clientX;
      g.lastY = e.clientY;
      return;
    }

    if (
      g.kind === "mouse_paint" &&
      ctrl.state.playerId !== null &&
      (ctrl.state.buildKind !== null || ctrl.state.actionMode !== null)
    ) {
      ctrl.tryDragActionAtWorld(w.x, w.y, false);
    }
  });

  ctrl.canvas.addEventListener("mouseleave", () => {
    ctrl.state.hasPointerHover = false;
    const kind = ctrl.gesture.kind;
    if (
      kind === "mouse_pan" ||
      kind === "mouse_paint" ||
      (kind === "minimap_scrub" && ctrl.gesture.pointerId === null)
    ) {
      ctrl.gesture = { kind: "idle" };
    }
  });

  ctrl.canvas.addEventListener("mousedown", (e) => {
    if (ctrl.state.playerId === null) return;
    if (e.button === 1) {
      e.preventDefault();
      ctrl.gesture = {
        kind: "mouse_pan",
        button: 1,
        startX: e.clientX,
        startY: e.clientY,
        lastX: e.clientX,
        lastY: e.clientY,
        moved: true,
      };
      return;
    }

    const minimapHit = ctrl.renderer.hitTestMinimap(e.clientX, e.clientY, ctrl.state.mapRadius);
    if (e.button === 0) {
      if (minimapHit) {
        ctrl.gesture = { kind: "minimap_scrub", pointerId: null };
        return;
      }
      const w = ctrl.renderer.screenToWorld(e.clientX, e.clientY);
      const inBuildArea = ctrl.isPointInBaseBuildArea(w.x, w.y);
      if (inBuildArea && (ctrl.state.buildKind !== null || ctrl.state.actionMode !== null)) {
        ctrl.gesture = {
          kind: "mouse_paint",
          mode: ctrl.state.buildKind !== null ? "build" : "action",
          lastSlotKey: "",
          lastBuildingId: -1,
        };
        const startedDrag = ctrl.handlePrimaryAction(e.clientX, e.clientY, false);
        if (!startedDrag && ctrl.gesture.kind === "mouse_paint") {
          ctrl.gesture = { kind: "idle" };
        }
      } else {
        ctrl.gesture = {
          kind: "mouse_pan",
          button: 0,
          startX: e.clientX,
          startY: e.clientY,
          lastX: e.clientX,
          lastY: e.clientY,
          moved: false,
        };
      }
    } else if (e.button === 2) {
      if (minimapHit) return;
      const w = ctrl.renderer.screenToWorld(e.clientX, e.clientY);
      const inBuildArea = ctrl.isPointInBaseBuildArea(w.x, w.y);
      if (
        ctrl.state.teleportSelectMode ||
        (inBuildArea && (ctrl.state.buildKind !== null || ctrl.state.actionMode !== null))
      ) {
        ctrl.cancelModes();
      } else {
        // Any RMB outside base (or inside base in normal mode) ALWAYS controls base movement & turret focus,
        // and clears any active build/action mode when clicking outside the base.
        if (!inBuildArea && (ctrl.state.buildKind !== null || ctrl.state.actionMode !== null)) {
          ctrl.cancelModes();
        }
        ctrl.issueBaseOrder(e.clientX, e.clientY);
      }
    }
  });

  window.addEventListener("mouseup", (e) => {
    const g = ctrl.gesture;
    if (e.button === 0) {
      if (g.kind === "minimap_scrub" && g.pointerId === null) {
        ctrl.gesture = { kind: "idle" };
        if (ctrl.state.playerId !== null) {
          ctrl.handlePrimaryAction(e.clientX, e.clientY, false);
        }
      } else if (g.kind === "mouse_pan" && g.button === 0) {
        const wasClick = !g.moved;
        ctrl.gesture = { kind: "idle" };
        if (wasClick && ctrl.state.playerId !== null) {
          ctrl.handlePrimaryAction(e.clientX, e.clientY, false);
        }
      } else if (g.kind === "mouse_paint") {
        ctrl.gesture = { kind: "idle" };
      }
    } else if (e.button === 1 && g.kind === "mouse_pan" && g.button === 1) {
      ctrl.gesture = { kind: "idle" };
    }
  });

  ctrl.canvas.addEventListener(
    "wheel",
    (e) => {
      e.preventDefault();
      const factor = e.deltaY < 0 ? 1.1 : 0.9;
      ctrl.renderer.zoomAt(factor, e.clientX, e.clientY);
    },
    { passive: false },
  );
}
