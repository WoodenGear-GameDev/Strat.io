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
}

interface FanGroup {
  el: HTMLDivElement;
  nodes: FanNode[];
  lastCx: number;
  lastCy: number;
  lastRadius: number;
}

const DEADZONE_PX = 28;
// Полувеер 140° к центру:
// Левый (5 плиток 44×44px, шаг 35°): при R=92px хорда ~55.3px (> 44px — широкий чистый зазор).
const BUILD_START_DEG = -80;
const BUILD_END_DEG = 60;
// Правый (4 плитки 44×44px, шаг 46.7°): зеркально [-100°, -240°], при R=88px хорда ~69.7px.
const ACT_START_DEG = -100;
const ACT_END_DEG = -240;

// Порядок по дуге: частые модули в центре под естественный свайп большого пальца, редкие по краям.
const BUILD_ITEMS: ReadonlyArray<FanItemDef> = [
  { key: "tool:3", label: "Узел", hintName: "Узел", toolCode: 3 },
  { key: "tool:0", label: "Ген", hintName: "Генератор", toolCode: 0 },
  { key: "tool:1", label: "Турель", hintName: "Турель", toolCode: 1 },
  { key: "tool:2", label: "Дроны", hintName: "Дроны", toolCode: 2 },
  { key: "tool:4", label: "Движок", hintName: "Движок", toolCode: 4 },
];

const ACT_ITEMS: ReadonlyArray<FanItemDef> = [
  { key: "tool:5", label: "Улучшить", hintName: "Улучшить", toolCode: 5, extraClass: "fan-upgrade" },
  { key: "tool:6", label: "Ремонт", hintName: "Ремонт", toolCode: 6 },
  { key: "tool:7", label: "Снести", hintName: "Снести", toolCode: 7, extraClass: "fan-sell" },
  { key: "tp", label: "Прыжок", hintName: "Гиперпрыжок", isTeleport: true, extraClass: "fan-warp" },
];

/** Монтирует мобильные боковые вееры и возвращает функцию `sync(state)` для обновления из `HudBridge`. */
export function mountMobileDock(actions: HudActions): (state: UiState) => void {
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

  // Создаём обе группы вееров один раз при старте — при открытии/закрытии меняется только `.is-open`.
  const groups: Record<FanSide, FanGroup> = {
    build: createFanGroup("build", BUILD_ITEMS),
    act: createFanGroup("act", ACT_ITEMS),
  };
  fanLayer.replaceChildren(groups.build.el, groups.act.el);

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
      return { btn, costEl, def };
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
        const rect = orbEl.getBoundingClientRect();
        orbCenterX = rect.left + rect.width * 0.5;
        orbCenterY = rect.top + rect.height * 0.5;
        setHovered(-1);
      } else {
        openFan(side, orbEl);
      }
    });

    orbEl.addEventListener("pointermove", (e) => {
      if (activePointerId !== e.pointerId || openSide !== side) {
        return;
      }
      const dx = e.clientX - orbCenterX;
      const dy = e.clientY - orbCenterY;
      if (Math.hypot(dx, dy) < DEADZONE_PX) {
        setHovered(-1);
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
    });

    const onEnd = (e: PointerEvent): void => {
      if (activePointerId !== e.pointerId) {
        return;
      }
      activePointerId = null;

      if (e.type === "pointerup" && moved && hoveredIdx >= 0 && openSide === side) {
        const node = groups[side].nodes[hoveredIdx];
        if (node) {
          activateItem(node.def);
        }
        closeFan();
        return;
      }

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
        return;
      }

      closeFan();
    };

    orbEl.addEventListener("pointerup", onEnd);
    orbEl.addEventListener("pointercancel", onEnd);
  }

  function layoutGroup(side: FanSide, orbEl: HTMLButtonElement): void {
    const rect = orbEl.getBoundingClientRect();
    orbCenterX = rect.left + rect.width * 0.5;
    orbCenterY = rect.top + rect.height * 0.5;

    const radius =
      side === "build"
        ? window.innerWidth < 340
          ? 86
          : 92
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
      const rad = ((startDeg + step * i) * Math.PI) / 180;
      const x = orbCenterX + Math.cos(rad) * radius;
      const y = orbCenterY + Math.sin(rad) * radius;
      node.btn.style.left = `${x.toFixed(1)}px`;
      node.btn.style.top = `${y.toFixed(1)}px`;
    });
  }

  function openFan(side: FanSide, orbEl: HTMLButtonElement): void {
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
  }

  function closeFan(): void {
    setHovered(-1);
    openSide = null;
    sticky = false;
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
    if (openSide === null || hoveredIdx < 0) {
      fanHint.classList.remove("is-visible");
      return;
    }
    const node = groups[openSide].nodes[hoveredIdx];
    if (!node) {
      fanHint.classList.remove("is-visible");
      return;
    }
    setText(fanHint, formatHintText(node.def, lastState));
    fanHint.classList.add("is-visible");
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
