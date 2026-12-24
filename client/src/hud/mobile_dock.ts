/**
 * Мобильный HUD (`<= 760px` или альбомный тач): боковые свайп-вееры стройки (`#orb-build`) и действий (`#orb-act`).
 * Оба веера монтируются 1 раз и плавно переключаются классом `.is-open` без пересоздания DOM.
 */
import type { HudActions, UiState } from "./bridge";
import { setText } from "./index";

type FanSide = "build" | "act";

interface FanItemDef {
  key: string;
  label: string;
  hintName: string;
  toolCode?: number;
  isTeleport?: boolean;
  extraClass?: string;
}

interface FanNode {
  btn: HTMLButtonElement;
  costEl: HTMLSpanElement | null;
  def: FanItemDef;
  x: number;
  y: number;
  angleDeg: number;
  pullX: number;
  pullY: number;
}

interface FanGroup {
  el: HTMLDivElement;
  nodes: FanNode[];
  lastCx: number;
  lastCy: number;
  lastRadius: number;
}

const DEADZONE_PX = 28;
// Единая физика тяги: кнопка едет за пальцем по всей длине резинки и сжимается в плотную точку (`ORB_MIN_SCALE`),
// которая уходит под выбранный кружок (`z-index: 1 < 2`), а между кружками завершает конец линии.
const ORB_MIN_SCALE = 0.26;
const HOVER_PULL_PX = 5;
const GUIDE_HINT_BUILD = "← Зажми и потяни";
const GUIDE_HINT_ACT = "Зажми и потяни →";
// Полный полувеер 180° (строго вверх–вниз от боковой кнопки):
// Левый (5 плиток 44×44px, шаг ровно 45°), правый (4 плитки 44×44px, шаг ровно 60°).
const BUILD_START_DEG = -90;
const BUILD_END_DEG = 90;
const ACT_START_DEG = -90;
const ACT_END_DEG = -270;

// Порядок по дуге: частые модули в центре под естественный свайп большого пальца, редкие по краям.
// Цветовое кодирование по ресурсу: энергия (золотой `fan-energy`) vs эссенция (красный `fan-essence`).
const BUILD_ITEMS: ReadonlyArray<FanItemDef> = [
  { key: "tool:3", label: "Узел", hintName: "Узел", toolCode: 3, extraClass: "fan-essence" },
  { key: "tool:0", label: "Ген", hintName: "Генератор", toolCode: 0, extraClass: "fan-energy" },
  { key: "tool:1", label: "Турель", hintName: "Турель", toolCode: 1, extraClass: "fan-energy" },
  { key: "tool:2", label: "Дроны", hintName: "Дроны", toolCode: 2, extraClass: "fan-energy" },
  { key: "tool:4", label: "Движок", hintName: "Движок", toolCode: 4, extraClass: "fan-essence" },
];

const ACT_ITEMS: ReadonlyArray<FanItemDef> = [
  { key: "tool:5", label: "Улучшить", hintName: "Улучшить", toolCode: 5, extraClass: "fan-upgrade" },
  { key: "tool:6", label: "Ремонт", hintName: "Ремонт", toolCode: 6 },
  { key: "tool:7", label: "Снести", hintName: "Снести", toolCode: 7, extraClass: "fan-sell" },
  { key: "tp", label: "Прыжок", hintName: "Гиперпрыжок", isTeleport: true, extraClass: "fan-warp" },
];

/** Монтирует мобильные боковые вееры и возвращает функцию `sync(state)` для обновления из `HudBridge`. */
export function mountMobileDock(actions: HudActions): (state: UiState) => void {
  const mobileDock = document.getElementById("mobile-dock") as HTMLDivElement;
  const fanLayer = document.getElementById("mobile-fan-layer") as HTMLDivElement;
  const fanHint = document.getElementById("mobile-fan-hint") as HTMLDivElement;
  const squadBar = document.getElementById("squad-bar") as HTMLDivElement;
  const orbBuild = document.getElementById("orb-build") as HTMLButtonElement;
  const orbBuildStage = document.getElementById("orb-build-stage") as HTMLSpanElement;
  const orbAct = document.getElementById("orb-act") as HTMLButtonElement;
  const orbActStage = document.getElementById("orb-act-stage") as HTMLSpanElement;

  const iconTemplates = collectIconTemplates();
  const defaultBuildIcon = orbBuildStage.querySelector("svg")?.cloneNode(true) ?? null;
  const defaultActIcon = orbActStage.querySelector("svg")?.cloneNode(true) ?? null;
  let activeActLabelEl: HTMLSpanElement | null = null;

  let lastState: UiState | null = null;
  let openSide: FanSide | null = null;
  let sticky = false;
  let hoveredIdx = -1;
  let activePointerId: number | null = null;
  let moved = false;
  let wasStickySameSide = false;
  let orbCenterX = 0;
  let orbCenterY = 0;
  let prevBuildIconKey = "";
  let prevActIconKey = "";

  // Создаём обе группы вееров, гнёзда и линию-стебель один раз при старте.
  const groups: Record<FanSide, FanGroup> = {
    build: createFanGroup("build", BUILD_ITEMS),
    act: createFanGroup("act", ACT_ITEMS),
  };
  const sockets: Record<FanSide, HTMLDivElement> = {
    build: createSocketEl(),
    act: createSocketEl(),
  };
  const tetherEl = document.createElement("div");
  tetherEl.className = "orb-tether";
  tetherEl.setAttribute("aria-hidden", "true");
  const flyerEl = document.createElement("div");
  flyerEl.className = "orb-flyer";
  flyerEl.setAttribute("aria-hidden", "true");
  let captureCleanupTimer: number | null = null;
  // Гнёзда и линия лежат в самом низу `#mobile-dock`, перелёт `.orb-flyer` — поверх орбов,
  // а сами вееры в `fanLayer` (`z-index: 2`), чтобы перетаскиваемый орб (`z-index: 1`) уходил строго под кружки.
  mobileDock.prepend(sockets.build, sockets.act, tetherEl);
  fanLayer.replaceChildren(groups.build.el, groups.act.el);
  mobileDock.appendChild(flyerEl);

  // Прозрачный бэкдроп в sticky-режиме: тап мимо кнопок веера закрывает его без утечки на канвас.
  fanLayer.addEventListener("pointerdown", (e) => {
    if (sticky && e.target === fanLayer) {
      e.stopPropagation();
      closeFan();
    }
  });

  bindOrb("build", orbBuild);
  bindOrb("act", orbAct);

  function createFanGroup(side: FanSide, items: ReadonlyArray<FanItemDef>): FanGroup {
    const el = document.createElement("div");
    el.className = "fan-group";
    el.setAttribute("aria-hidden", "true");

    const nodes = items.map((def) => {
      const btn = document.createElement("button");
      btn.type = "button";
      btn.className = def.extraClass ? `fan-item ${def.extraClass}` : "fan-item";
      btn.setAttribute("aria-label", def.hintName);

      const svgTpl = iconTemplates.get(def.key);
      if (svgTpl) {
        const svg = svgTpl.cloneNode(true) as SVGSVGElement;
        svg.setAttribute("class", "fan-svg");
        btn.appendChild(svg);
      }

      let costEl: HTMLSpanElement | null = null;
      if (side === "build") {
        costEl = document.createElement("span");
        costEl.className = "fan-cost";
        btn.appendChild(costEl);
      }

      btn.addEventListener("pointerdown", (e) => e.stopPropagation());
      btn.addEventListener("click", (e) => {
        e.stopPropagation();
        activateItem(def);
        closeFan();
      });

      el.appendChild(btn);
      return { btn, costEl, def, x: 0, y: 0, angleDeg: 0, pullX: 0, pullY: 0 };
    });

    return { el, nodes, lastCx: -1, lastCy: -1, lastRadius: -1 };
  }

  function bindOrb(side: FanSide, orbEl: HTMLButtonElement): void {
    orbEl.addEventListener("pointerdown", (e) => {
      e.preventDefault();
      e.stopPropagation();
      wasStickySameSide = sticky && openSide === side;
      activePointerId = e.pointerId;
      moved = false;
      sticky = false;
      fanLayer.classList.remove("is-sticky");
      try {
        orbEl.setPointerCapture(e.pointerId);
      } catch {
        // Часть мобильных браузеров отклоняет capture на синтетических событиях.
      }
      if (wasStickySameSide) {
        orbCenterX = orbEl.offsetLeft + orbEl.offsetWidth * 0.5;
        orbCenterY = orbEl.offsetTop + orbEl.offsetHeight * 0.5;
        setHovered(-1);
      } else {
        openFan(side, orbEl);
      }
      orbEl.classList.add("is-dragging");
    });

    orbEl.addEventListener("pointermove", (e) => {
      if (activePointerId !== e.pointerId || openSide !== side) {
        return;
      }
      const dx = e.clientX - orbCenterX;
      const dy = e.clientY - orbCenterY;
      const dist = Math.hypot(dx, dy);

      if (dist < DEADZONE_PX) {
        setHovered(-1);
        updateOrbDrag(side, orbEl, dx, dy, dist, false);
        return;
      }
      moved = true;
      let deg = (Math.atan2(dy, dx) * 180) / Math.PI;
      if (side === "act" && deg > 0) {
        deg -= 360;
      }
      const [startDeg, endDeg] =
        side === "build" ? [BUILD_START_DEG, BUILD_END_DEG] : [ACT_START_DEG, ACT_END_DEG];
      const clamped = Math.max(Math.min(startDeg, endDeg), Math.min(Math.max(startDeg, endDeg), deg));
      const count = groups[side].nodes.length;
      const step = (endDeg - startDeg) / (count - 1);
      const idx = Math.max(0, Math.min(count - 1, Math.round((clamped - startDeg) / step)));
      setHovered(idx);
      updateOrbDrag(side, orbEl, dx, dy, dist, true);
    });

    const onEnd = (e: PointerEvent): void => {
      if (activePointerId !== e.pointerId) {
        return;
      }
      activePointerId = null;

      if (e.type === "pointerup" && moved && hoveredIdx >= 0 && openSide === side) {
        const node = groups[side].nodes[hoveredIdx];
        if (node) {
          // Захватываем выбранный пункт: линия втягивается, а пункт физически летит в гнездо.
          launchCaptureFlight(side, orbEl, node);
          activateItem(node.def);
        } else {
          resetOrbDrag(side, orbEl);
        }
        closeFan(true);
        return;
      }

      resetOrbDrag(side, orbEl);

      // Короткий тап без свайпа: первый тап открывает sticky-веер, второй тап по этой же кнопке
      // сбрасывает активный инструмент и закрывает веер (без привязки к таймеру).
      if (e.type === "pointerup" && !moved) {
        if (wasStickySameSide) {
          clearActiveToolForSide(side);
          closeFan();
          return;
        }
        sticky = true;
        fanLayer.classList.add("is-sticky");
        updateFanHint();
        return;
      }

      closeFan();
    };

    orbEl.addEventListener("pointerup", onEnd);
    orbEl.addEventListener("pointercancel", onEnd);
  }

  function createSocketEl(): HTMLDivElement {
    const el = document.createElement("div");
    el.className = "orb-socket";
    el.setAttribute("aria-hidden", "true");
    return el;
  }

  function cancelCaptureFlight(): void {
    if (captureCleanupTimer !== null) {
      window.clearTimeout(captureCleanupTimer);
      captureCleanupTimer = null;
    }
    flyerEl.className = "orb-flyer";
    flyerEl.style.transform = "";
    tetherEl.classList.remove("is-retracting");
    orbBuild.classList.remove("is-waiting-capture", "is-receiving-capture");
    orbAct.classList.remove("is-waiting-capture", "is-receiving-capture");
    for (const side of ["build", "act"] as const) {
      for (const node of groups[side].nodes) {
        node.btn.classList.remove("is-captured");
      }
    }
  }

  /**
   * Запускает обратную анимацию захвата:
   * - пока пункт (`.orb-flyer`) летит в гнездо, сам `orbEl` скрыт (`.is-waiting-capture`),
   *   а пунктирное гнездо остаётся видимым;
   * - в момент стыковки в гнезде (`~170ms`) `orbEl` мягко проявляется, а `.orb-flyer` растворяется в нём.
   */
  function launchCaptureFlight(side: FanSide, orbEl: HTMLButtonElement, node: FanNode): void {
    cancelCaptureFlight();

    const stageEl = side === "build" ? orbBuildStage : orbActStage;
    orbEl.classList.remove("is-dragging");
    orbEl.classList.add("is-waiting-capture");
    orbEl.style.transform = "";
    stageEl.style.opacity = "";

    // Прячем оригинал на дуге на время полёта, чтобы пункт не двоился.
    node.btn.classList.add("is-captured");

    // Резинка плавно втягивается обратно в гнездо синхронно с полётом пункта (`260ms`).
    tetherEl.classList.add("is-retracting");
    tetherEl.classList.remove("is-visible");
    tetherEl.style.width = "0px";

    // Клонируем иконку пункта в летающий дубликат на точной позиции подтянутой плитки.
    const startX = node.x + node.pullX;
    const startY = node.y + node.pullY;
    const dxToOrb = orbCenterX - startX;
    const dyToOrb = orbCenterY - startY;

    flyerEl.className = node.def.extraClass
      ? `orb-flyer ${node.def.extraClass} is-visible`
      : "orb-flyer is-visible";
    flyerEl.style.left = `${startX.toFixed(1)}px`;
    flyerEl.style.top = `${startY.toFixed(1)}px`;
    // Сам `.orb-flyer` имеет финальный размер 54×54 (как `.corner-orb`), а на дуге стартует с `scale(0.86)` (~46px).
    flyerEl.style.transform = "translate3d(0px, 0px, 0) scale(0.86)";

    const flyerLabel =
      node.def.isTeleport && lastState && lastState.teleport_cost > 0
        ? `${Math.round(lastState.teleport_cost)}Э`
        : node.def.label;
    const face = document.createElement("span");
    face.className = "orb-face has-label";
    const iconWrap = document.createElement("span");
    iconWrap.className = "orb-icon";
    const svgTpl = iconTemplates.get(node.def.key);
    if (svgTpl) {
      const svg = svgTpl.cloneNode(true) as SVGSVGElement;
      svg.setAttribute("class", "orb-svg");
      iconWrap.appendChild(svg);
    }
    const labelEl = document.createElement("span");
    labelEl.className = "orb-label";
    labelEl.textContent = flyerLabel;
    face.append(iconWrap, labelEl);
    flyerEl.replaceChildren(face);

    requestAnimationFrame(() => {
      requestAnimationFrame(() => {
        orbEl.classList.remove("is-waiting-capture");
        orbEl.classList.add("is-receiving-capture");
        sockets[side].classList.remove("is-visible");
        flyerEl.classList.add("is-flying");
        // При прилёте в гнездо `scale(1)` даёт точное 1-в-1 совпадение с 54×54 `.corner-orb` (без искажения шрифта и рамки).
        flyerEl.style.transform = `translate3d(${dxToOrb.toFixed(1)}px, ${dyToOrb.toFixed(1)}px, 0) scale(1)`;
      });
    });

    captureCleanupTimer = window.setTimeout(() => {
      cancelCaptureFlight();
    }, 320);
  }

  /**
   * Смещает угловую кнопку за пальцем на обеих сторонах:
   * - кнопка резиново отрывается от гнезда и сжимается в компактную плотную шайбу (`ORB_MIN_SCALE`);
   * - пока в deadzone, линия заканчивается ровно в центре шайбы;
   * - при наведении на пункт линия дотягивается прямо до выбранного пункта (под кружком),
   *   а шайба сидит на этой линии, не перекрывая плитки.
   */
  function updateOrbDrag(
    side: FanSide,
    orbEl: HTMLButtonElement,
    dx: number,
    dy: number,
    dist: number,
    engaged: boolean,
  ): void {
    const socket = sockets[side];
    const stageEl = side === "build" ? orbBuildStage : orbActStage;
    tetherEl.classList.remove("is-retracting");
    if (dist < 2) {
      orbEl.style.transform = "";
      stageEl.style.opacity = "";
      socket.classList.remove("is-visible");
      tetherEl.classList.remove("is-visible", "is-engaged");
      return;
    }

    socket.style.left = `${orbCenterX.toFixed(1)}px`;
    socket.style.top = `${orbCenterY.toFixed(1)}px`;
    socket.classList.add("is-visible");

    // Кнопка и резинка (`.orb-tether`) — единое целое: оба конца намертво привязаны
    // (гнездо ↔ центр перетаскиваемой кнопки) и следуют за пальцем абсолютно непрерывно, без дискретных скачков.
    const reach = Math.max(1, groups[side].lastRadius - HOVER_PULL_PX);
    const travel = Math.min(dist, reach);
    const collapseT = travel / reach;
    const scale = ORB_MIN_SCALE + (1 - ORB_MIN_SCALE) * (1 - collapseT * collapseT);

    const nx = dx / dist;
    const ny = dy / dist;
    const tx = nx * travel;
    const ty = ny * travel;
    orbEl.style.transform = `translate3d(${tx.toFixed(1)}px, ${ty.toFixed(1)}px, 0) scale(${scale.toFixed(3)})`;

    // Иконка внутри остаётся чёткой в начале тяги и мягко гаснет во второй половине пути.
    const stageOpacity = Math.max(0, 1 - Math.max(0, (collapseT - 0.35) / 0.45));
    stageEl.style.opacity = stageOpacity.toFixed(3);

    // Резинка всегда натянута строго от центра гнезда до текущей позиции кнопки.
    const angleDeg = (Math.atan2(dy, dx) * 180) / Math.PI;
    tetherEl.style.left = `${orbCenterX.toFixed(1)}px`;
    tetherEl.style.top = `${orbCenterY.toFixed(1)}px`;
    tetherEl.style.width = `${travel.toFixed(1)}px`;
    tetherEl.style.transform = `translateY(-50%) rotate(${angleDeg.toFixed(1)}deg)`;
    tetherEl.classList.add("is-visible");
    tetherEl.classList.toggle("is-engaged", engaged && hoveredIdx >= 0);
  }

  function resetOrbDrag(side: FanSide, orbEl: HTMLButtonElement): void {
    const stageEl = side === "build" ? orbBuildStage : orbActStage;
    orbEl.classList.remove("is-dragging");
    orbEl.style.transform = "";
    stageEl.style.opacity = "";
    sockets[side].classList.remove("is-visible");
    // При отмене резинка тоже плавно втягивается в 0 синхронно с возвратом кнопки.
    tetherEl.classList.add("is-retracting");
    tetherEl.classList.remove("is-visible", "is-engaged");
    tetherEl.style.width = "0px";
  }

  function layoutGroup(side: FanSide, orbEl: HTMLButtonElement): void {
    // offsetLeft/offsetTop не зависят от текущего CSS transform, поэтому центр гнезда не дрейфует.
    orbCenterX = orbEl.offsetLeft + orbEl.offsetWidth * 0.5;
    orbCenterY = orbEl.offsetTop + orbEl.offsetHeight * 0.5;

    const radius =
      side === "build"
        ? window.innerWidth < 340
          ? 84
          : 88
        : 88;

    const group = groups[side];
    if (
      Math.abs(group.lastCx - orbCenterX) < 0.5 &&
      Math.abs(group.lastCy - orbCenterY) < 0.5 &&
      group.lastRadius === radius
    ) {
      return;
    }

    group.lastCx = orbCenterX;
    group.lastCy = orbCenterY;
    group.lastRadius = radius;
    group.el.style.transformOrigin = `${orbCenterX.toFixed(1)}px ${orbCenterY.toFixed(1)}px`;

    const [startDeg, endDeg] =
      side === "build" ? [BUILD_START_DEG, BUILD_END_DEG] : [ACT_START_DEG, ACT_END_DEG];
    const step = (endDeg - startDeg) / (group.nodes.length - 1);

    group.nodes.forEach((node, i) => {
      const angleDeg = startDeg + step * i;
      const rad = (angleDeg * Math.PI) / 180;
      const cos = Math.cos(rad);
      const sin = Math.sin(rad);
      const x = orbCenterX + cos * radius;
      const y = orbCenterY + sin * radius;
      const pullX = -cos * HOVER_PULL_PX;
      const pullY = -sin * HOVER_PULL_PX;
      node.x = x;
      node.y = y;
      node.angleDeg = angleDeg;
      node.pullX = pullX;
      node.pullY = pullY;
      node.btn.style.left = `${x.toFixed(1)}px`;
      node.btn.style.top = `${y.toFixed(1)}px`;
      // Вектор лёгкого притягивания выбранной плитки в сторону гнезда.
      node.btn.style.setProperty("--pull-x", `${pullX.toFixed(1)}px`);
      node.btn.style.setProperty("--pull-y", `${pullY.toFixed(1)}px`);
    });
  }

  function openFan(side: FanSide, orbEl: HTMLButtonElement): void {
    cancelCaptureFlight();
    setHovered(-1);
    layoutGroup(side, orbEl);

    const other: FanSide = side === "build" ? "act" : "build";
    groups[other].el.classList.remove("is-open");
    groups[other].el.setAttribute("aria-hidden", "true");

    openSide = side;
    syncOpenFanState(lastState);

    groups[side].el.classList.add("is-open");
    groups[side].el.setAttribute("aria-hidden", "false");
    orbBuild.classList.toggle("is-open", side === "build");
    orbAct.classList.toggle("is-open", side === "act");
    squadBar.classList.add("is-dimmed");
    fanLayer.setAttribute("aria-hidden", "false");
    updateFanHint();
  }

  function closeFan(keepCaptureFlight = false): void {
    // Сначала снимаем openSide, чтобы при закрытии плашка не перескакивала на «Зажми и потяни» во время fade-out.
    const prevSide = openSide;
    openSide = null;
    sticky = false;
    if (prevSide !== null && hoveredIdx >= 0 && hoveredIdx < groups[prevSide].nodes.length) {
      groups[prevSide].nodes[hoveredIdx].btn.classList.remove("is-hovered");
    }
    hoveredIdx = -1;
    fanHint.classList.remove("is-visible");

    if (!keepCaptureFlight) {
      resetOrbDrag("build", orbBuild);
      resetOrbDrag("act", orbAct);
    }
    groups.build.el.classList.remove("is-open");
    groups.build.el.setAttribute("aria-hidden", "true");
    groups.act.el.classList.remove("is-open");
    groups.act.el.setAttribute("aria-hidden", "true");
    orbBuild.classList.remove("is-open");
    orbAct.classList.remove("is-open");
    squadBar.classList.remove("is-dimmed");
    fanLayer.classList.remove("is-sticky");
    fanLayer.setAttribute("aria-hidden", "true");
  }

  function setHovered(idx: number): void {
    if (idx === hoveredIdx) {
      return;
    }
    const nodes = openSide !== null ? groups[openSide].nodes : null;
    if (nodes && hoveredIdx >= 0 && hoveredIdx < nodes.length) {
      nodes[hoveredIdx].btn.classList.remove("is-hovered");
    }
    hoveredIdx = idx;
    if (nodes && hoveredIdx >= 0 && hoveredIdx < nodes.length) {
      nodes[hoveredIdx].btn.classList.add("is-hovered");
      navigator.vibrate?.(8);
    }
    updateFanHint();
  }

  function updateFanHint(): void {
    if (openSide === null) {
      fanHint.classList.remove("is-visible");
      return;
    }

    // Пока палец просто зажат в deadzone (ещё не sticky и не выбран пункт) — не показываем подсказку,
    // чтобы при коротком тапе переход в sticky сразу открыл «Зажми и потяни» без 220ms задержки.
    if (!sticky && hoveredIdx < 0) {
      fanHint.classList.remove("is-visible");
      return;
    }

    fanHint.classList.remove(
      "is-guide",
      "is-immediate",
      "is-tooltip-left",
      "is-tooltip-right",
      "tone-energy",
      "tone-essence",
      "tone-upgrade",
      "tone-sell",
      "tone-warp",
    );

    // В sticky-режиме (открыли тапом) подсказка появляется сразу, без свайповой задержки 220ms.
    if (sticky) {
      fanHint.classList.add("is-immediate");
    }

    if (hoveredIdx < 0) {
      const radius = groups[openSide].lastRadius;
      setText(fanHint, openSide === "build" ? GUIDE_HINT_BUILD : GUIDE_HINT_ACT);
      if (openSide === "build") {
        // Прямо напротив левой кнопки сразу за дугой веера — в центре взгляда, стрелка указывает на кнопку.
        fanHint.style.left = `${(orbCenterX + radius + 30).toFixed(1)}px`;
        fanHint.style.top = `${orbCenterY.toFixed(1)}px`;
        fanHint.classList.add("is-visible", "is-guide", "is-tooltip-right");
      } else {
        // Прямо напротив правой кнопки сразу за дугой веера — стрелка указывает на кнопку.
        fanHint.style.left = `${(orbCenterX - radius - 22).toFixed(1)}px`;
        fanHint.style.top = `${orbCenterY.toFixed(1)}px`;
        fanHint.classList.add("is-visible", "is-guide", "is-tooltip-left");
      }
      return;
    }

    const node = groups[openSide].nodes[hoveredIdx];
    if (!node) {
      fanHint.classList.remove("is-visible");
      return;
    }

    setText(fanHint, formatHintText(node.def, lastState));
    if (node.def.extraClass === "fan-energy") {
      fanHint.classList.add("tone-energy");
    } else if (node.def.extraClass === "fan-essence") {
      fanHint.classList.add("tone-essence");
    } else if (node.def.extraClass === "fan-upgrade") {
      fanHint.classList.add("tone-upgrade");
    } else if (node.def.extraClass === "fan-sell") {
      fanHint.classList.add("tone-sell");
    } else if (node.def.extraClass === "fan-warp") {
      fanHint.classList.add("tone-warp");
    }

    // Вариант 3 на обеих сторонах: плавающий тултип прямо рядом с выбранным кружком (внутрь к центру экрана).
    if (openSide === "build") {
      fanHint.style.left = `${(node.x + node.pullX + 32).toFixed(1)}px`;
      fanHint.style.top = `${(node.y + node.pullY).toFixed(1)}px`;
      fanHint.classList.add("is-visible", "is-tooltip-right");
    } else {
      fanHint.style.left = `${(node.x + node.pullX - 32).toFixed(1)}px`;
      fanHint.style.top = `${(node.y + node.pullY).toFixed(1)}px`;
      fanHint.classList.add("is-visible", "is-tooltip-left");
    }
  }

  function isItemActive(def: FanItemDef, s: UiState | null): boolean {
    if (!s) {
      return false;
    }
    return def.isTeleport
      ? s.teleport_aim
      : def.toolCode !== undefined && s.active_tool_code === def.toolCode;
  }

  function clearActiveToolForSide(side: FanSide): void {
    if (!lastState) {
      return;
    }
    if (side === "build") {
      if (lastState.active_tool_code >= 0 && lastState.active_tool_code <= 4) {
        actions.onSelectTool(lastState.active_tool_code);
      }
      return;
    }
    if (lastState.teleport_aim) {
      actions.onTeleportAim();
    } else if (lastState.active_tool_code >= 5 && lastState.active_tool_code <= 7) {
      actions.onSelectTool(lastState.active_tool_code);
    }
  }

  function activateItem(def: FanItemDef): void {
    // Повторный выбор уже активного инструмента не сбрасывает его — сброс идёт по двойному тапу на орб.
    if (isItemActive(def, lastState)) {
      return;
    }
    if (def.isTeleport) {
      actions.onTeleportAim();
    } else if (def.toolCode !== undefined) {
      actions.onSelectTool(def.toolCode);
    }
  }

  function syncOpenFanState(s: UiState | null): void {
    if (!s || openSide === null) {
      return;
    }
    for (const node of groups[openSide].nodes) {
      const isActive = node.def.isTeleport
        ? s.teleport_aim
        : node.def.toolCode !== undefined && s.active_tool_code === node.def.toolCode;
      node.btn.classList.toggle("is-active", isActive);

      if (node.costEl && node.def.toolCode !== undefined && node.def.toolCode < s.build_costs.length) {
        const cost = s.build_costs[node.def.toolCode];
        node.btn.classList.toggle("unaffordable", !cost.can_afford);
        setText(
          node.costEl,
          cost.unlocked ? formatCompactCost(cost.energy, cost.essence) : `Я${cost.required_hq_level}`,
        );
      }
    }
    if (hoveredIdx >= 0) {
      updateFanHint();
    }
  }

  return (s: UiState): void => {
    lastState = s;

    // 1. Левый угол — плавный crossfade всего содержимого (иконка + подпись) при любой смене режима.
    const buildDef =
      s.active_tool_code >= 0 && s.active_tool_code <= 4
        ? BUILD_ITEMS.find((item) => item.toolCode === s.active_tool_code) ?? null
        : null;
    orbBuild.classList.toggle("has-tool", buildDef !== null);
    orbBuild.classList.toggle("tone-energy", buildDef?.extraClass === "fan-energy");
    orbBuild.classList.toggle("tone-essence", buildDef?.extraClass === "fan-essence");
    const nextBuildKey = buildDef ? buildDef.key : "default";
    if (nextBuildKey !== prevBuildIconKey) {
      const animate = prevBuildIconKey !== "";
      prevBuildIconKey = nextBuildKey;
      crossfadeOrbFace(
        orbBuildStage,
        buildDef ? iconTemplates.get(buildDef.key) ?? null : defaultBuildIcon,
        buildDef ? buildDef.label : null,
        animate,
      );
    }

    // 2. Правый угол — плавный crossfade содержимого и цвета при любой смене действия.
    const actDef = s.teleport_aim
      ? ACT_ITEMS.find((item) => item.isTeleport) ?? null
      : s.active_tool_code >= 5 && s.active_tool_code <= 7
        ? ACT_ITEMS.find((item) => item.toolCode === s.active_tool_code) ?? null
        : null;
    orbAct.classList.toggle("has-tool", actDef !== null);
    orbAct.classList.toggle("tone-upgrade", !s.teleport_aim && s.active_tool_code === 5);
    orbAct.classList.toggle("tone-sell", !s.teleport_aim && s.active_tool_code === 7);
    orbAct.classList.toggle("tone-warp", s.teleport_aim);
    const actText = actDef
      ? s.teleport_aim && s.teleport_cost > 0
        ? `${Math.round(s.teleport_cost)}Э`
        : actDef.label
      : null;
    const nextActKey = actDef ? actDef.key : "default";
    if (nextActKey !== prevActIconKey) {
      const animate = prevActIconKey !== "";
      prevActIconKey = nextActKey;
      activeActLabelEl = crossfadeOrbFace(
        orbActStage,
        actDef ? iconTemplates.get(actDef.key) ?? null : defaultActIcon,
        actText,
        animate,
      );
    } else if (activeActLabelEl && actText !== null) {
      setText(activeActLabelEl, actText);
    }

    // 4. Обновление цен и статусов открытого веера без пересоздания DOM.
    if (openSide !== null) {
      syncOpenFanState(s);
    }
  };
}

function collectIconTemplates(): Map<string, SVGSVGElement> {
  const map = new Map<string, SVGSVGElement>();
  // Берём все 9 иконок прямо из десктопного `.toolbar` — единый визуальный язык 1-в-1.
  for (let code = 0; code <= 7; code += 1) {
    const svg = document.querySelector<SVGSVGElement>(`.toolbar [data-tool="${code}"] svg`);
    if (svg) {
      map.set(`tool:${code}`, svg.cloneNode(true) as SVGSVGElement);
    }
  }
  const tpSvg = document.querySelector<SVGSVGElement>("#btn-tp svg");
  if (tpSvg) {
    map.set("tp", tpSvg.cloneNode(true) as SVGSVGElement);
  }
  return map;
}

/**
 * Плавно кроссфейдит внутренний слой орба (иконка + опциональная подпись).
 * Двойной rAF гарантирует отрисовку стартового `opacity: 0` до начала перехода `0 -> 1`,
 * пока предыдущий слой синхронно уходит `1 -> 0` — без мерцания и пустых кадров.
 */
function crossfadeOrbFace(
  stage: HTMLSpanElement,
  template: Node | null,
  label: string | null,
  animate: boolean,
): HTMLSpanElement | null {
  const face = document.createElement("span");
  face.className = label ? "orb-face has-label" : "orb-face";

  const iconWrap = document.createElement("span");
  iconWrap.className = "orb-icon";
  if (template) {
    const clone = template.cloneNode(true);
    if (clone instanceof SVGSVGElement) {
      clone.setAttribute("class", "orb-svg");
    }
    iconWrap.appendChild(clone);
  }
  face.appendChild(iconWrap);

  let labelEl: HTMLSpanElement | null = null;
  if (label !== null) {
    labelEl = document.createElement("span");
    labelEl.className = "orb-label";
    labelEl.textContent = label;
    face.appendChild(labelEl);
  }

  if (!animate) {
    stage.replaceChildren(face);
    return labelEl;
  }

  // Все текущие слои плавно уводим в 0 и чистим по завершению transition.
  for (const prev of Array.from(stage.children)) {
    if (prev.classList.contains("is-leaving")) {
      continue;
    }
    prev.classList.add("is-leaving");
    prev.addEventListener("transitionend", () => prev.remove(), { once: true });
    window.setTimeout(() => prev.remove(), 300);
  }

  face.classList.add("is-entering");
  stage.appendChild(face);
  requestAnimationFrame(() => {
    requestAnimationFrame(() => {
      face.classList.remove("is-entering");
    });
  });

  return labelEl;
}

/** Сверхкомпактный формат цены для бейджа под круглой плиткой (`150`, `40Э+10`, `15С`). */
function formatCompactCost(energy: number, essence: number): string {
  const e = Math.round(energy);
  const s = Math.round(essence);
  if (s > 0 && e > 0) {
    return `${e}Э+${s}`;
  }
  return s > 0 ? `${s}С` : String(e);
}

/** Форматирует строку для центральной плашки `.mobile-fan-hint` при наведении на сектор веера. */
function formatHintText(def: FanItemDef, s: UiState | null): string {
  if (def.isTeleport) {
    return s && s.teleport_cost > 0
      ? `${def.hintName} · ${Math.round(s.teleport_cost)} Эн.`
      : def.hintName;
  }
  if (def.toolCode !== undefined && def.toolCode <= 4 && s && def.toolCode < s.build_costs.length) {
    const cost = s.build_costs[def.toolCode];
    if (!cost.unlocked) {
      return `${def.hintName} · Ядро ${cost.required_hq_level}`;
    }
    return `${def.hintName} · ${formatCompactCost(cost.energy, cost.essence)}`;
  }
  return def.hintName;
}
