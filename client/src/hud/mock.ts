import {
  HudActionCode,
  HudTool,
  type HudState,
  type OnHudAction,
  type SelectedBuildingState,
} from "./types.js";

export interface MockHudDriver {
  onHudAction: OnHudAction;
  dispose: () => void;
}

const MOCK_BUILDINGS: readonly SelectedBuildingState[] = [
  {
    id: 1,
    kind: "core",
    level: 1,
    maxLevel: 1,
    hp: 920,
    maxHp: 1000,
    isPaused: false,
    upgradeCost: null,
    sellRefund: null,
    canRepair: true,
  },
  {
    id: 2,
    kind: "generator",
    level: 1,
    maxLevel: 2,
    hp: 150,
    maxHp: 150,
    isPaused: false,
    upgradeCost: 60,
    sellRefund: 25,
    canRepair: false,
  },
  {
    id: 3,
    kind: "turret",
    level: 1,
    maxLevel: 2,
    hp: 185,
    maxHp: 260,
    isPaused: false,
    upgradeCost: 95,
    sellRefund: 40,
    canRepair: true,
  },
  {
    id: 4,
    kind: "barracks",
    level: 1,
    maxLevel: 2,
    hp: 210,
    maxHp: 300,
    isPaused: true,
    upgradeCost: 110,
    sellRefund: 45,
    canRepair: true,
  },
];

function createInitialState(): HudState {
  const initialSelected = MOCK_BUILDINGS[2];
  return {
    energy: 145,
    energyCap: 300,
    energyIncome: 12.5,
    isOvercap: false,
    score: 420,
    fps: 60,
    rttMs: 28,
    activeTool: HudTool.Select,
    autoReinforce: true,
    squadCount: 6,
    squadCap: 10,
    selected: initialSelected ? { ...initialSelected } : null,
    gameOver: null,
    matchLeaderboard: [
      { name: "AstraCore", score: 4820 },
      { name: "Vanguard_04", score: 3190 },
      { name: "NovaPulse", score: 1840 },
      { name: "Вы (Mock)", score: 420, isSelf: true },
      { name: "Kestrel", score: 290 },
    ],
    minimap: {
      mapRadius: 3200,
      ring1Radius: 1400,
      ring2Radius: 2450,
      camX: -1250,
      camY: 780,
      bases: [
        { x: -1250, y: 780, radius: 180, isOwn: true },
        { x: 240, y: -310, radius: 210, isOwn: false, topRank: 1 },
        { x: -480, y: -1120, radius: 195, isOwn: false, topRank: 2 },
        { x: 1180, y: 620, radius: 185, isOwn: false, topRank: 3 },
        { x: 640, y: 1420, radius: 170, isOwn: false, isHive: true },
        { x: -1780, y: -420, radius: 160, isOwn: false },
      ],
      heatZones: [
        { x: -220, y: -480, intensity: 0.85 },
        { x: 960, y: 420, intensity: 0.55 },
      ],
      attractors: [
        { x: 0, y: 0, isRespawning: false },
        { x: -1100, y: -1450, isRespawning: true },
      ],
      teleportFlashes: [{ x: 420, y: -920, progress: 0.35 }],
      intruders: [
        { x: -840, y: 420, tier: 2 },
        { x: 510, y: 980, tier: 1 },
      ],
    },
  };
}

export function createMockHudDriver(
  root: HTMLElement,
  onRender: (state: HudState) => void,
  onReturnToLobby?: () => void,
): MockHudDriver {
  let state: HudState = createInitialState();
  let buildingCycleIdx = 2;
  let tick = 0;

  const emit = (): void => {
    onRender(state);
  };

  const onHudAction: OnHudAction = (actionCode, arg) => {
    switch (actionCode) {
      case HudActionCode.SelectTool:
        state.activeTool = arg as HudTool;
        break;
      case HudActionCode.ToggleAutoReinforce:
        state.autoReinforce = arg !== 0;
        break;
      case HudActionCode.UpgradeSelected:
        if (
          state.selected &&
          state.selected.upgradeCost !== null &&
          state.energy >= state.selected.upgradeCost
        ) {
          state.energy -= state.selected.upgradeCost;
          state.selected = {
            ...state.selected,
            level: Math.min(state.selected.maxLevel, state.selected.level + 1),
            upgradeCost: null,
            maxHp: Math.round(state.selected.maxHp * 1.4),
            hp: Math.round(state.selected.hp * 1.4),
          };
          state.score += 50;
        }
        break;
      case HudActionCode.RepairSelected:
        if (state.selected && state.selected.canRepair) {
          state.selected = {
            ...state.selected,
            hp: state.selected.maxHp,
            canRepair: false,
          };
        }
        break;
      case HudActionCode.SellSelected:
        if (state.selected && state.selected.sellRefund !== null) {
          state.energy += state.selected.sellRefund;
          state.isOvercap = state.energy > state.energyCap;
          state.selected = null;
        }
        break;
      case HudActionCode.SendSquad:
        if (state.squadCount > 0) {
          state.score += 10;
        }
        break;
      case HudActionCode.RecallSquad:
        state.squadCount = Math.min(state.squadCap, state.squadCount + 1);
        break;
      case HudActionCode.Respawn:
        state = createInitialState();
        break;
    }
    emit();
  };

  // Small dev-only toolbar for ?mock=1 state previews
  const mockBar = document.createElement("div");
  mockBar.style.cssText =
    "position:fixed;top:14px;right:250px;z-index:20;display:flex;gap:6px;pointer-events:auto;flex-wrap:wrap;justify-content:flex-end;";

  const addMockBtn = (label: string, onClick: () => void): void => {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.className = "hud-btn";
    btn.textContent = label;
    btn.addEventListener("click", onClick);
    mockBar.append(btn);
  };

  addMockBtn("Cycle Selected", () => {
    buildingCycleIdx = (buildingCycleIdx + 1) % (MOCK_BUILDINGS.length + 1);
    const next = MOCK_BUILDINGS[buildingCycleIdx];
    state.selected = next ? { ...next } : null;
    emit();
  });

  addMockBtn("Toggle Overcap", () => {
    state.isOvercap = !state.isOvercap;
    state.energy = state.isOvercap ? state.energyCap + 65 : Math.min(state.energy, state.energyCap);
    state.energyIncome = state.isOvercap ? 0 : 12.5;
    emit();
  });

  addMockBtn("GameOver", () => {
    state.gameOver =
      state.gameOver === null
        ? {
            killerName: "Vanguard_04",
            survivalSec: 214,
            score: state.score,
            modulesBuilt: 11,
            dronesKilled: 34,
          }
        : null;
    emit();
  });

  if (onReturnToLobby) {
    addMockBtn("Lobby", onReturnToLobby);
  }

  root.append(mockBar);

  const timer = window.setInterval(() => {
    tick += 1;
    if (!state.gameOver) {
      if (!state.isOvercap) {
        state.energy = Math.min(state.energyCap, state.energy + state.energyIncome * 0.2);
      }
      state.fps = 58 + (tick % 4);
      state.rttMs = 24 + ((tick * 3) % 11);
    }
    emit();
  }, 200);

  emit();

  return {
    onHudAction,
    dispose: () => {
      window.clearInterval(timer);
      mockBar.remove();
    },
  };
}
