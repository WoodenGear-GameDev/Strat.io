/**
 * Автономный мок-транспорт (`?mock=1`) для отладки HUD без Rust/WASM и сервера.
 * Опирается на docs/client_and_controls.md §1–§2 и docs/roadmap.md (Этап B.1).
 */
import {
  createHudBridge,
  type HudAction,
  type HudBridge,
  type HudSelectionState,
  type HudState,
} from "../hud/bridge";

/** Интервал обновления мок-состояния (200 мс — совпадает с целевым троттлингом HUD). */
const MOCK_TICK_MS = 200;

/** Управление запущенным мок-режимом (мост и функция остановки таймера). */
export interface MockTransportHandle {
  readonly bridge: HudBridge;
  stop(): void;
}

/**
 * Запускает автономный `?mock=1` режим: создаёт `HudBridge`, периодически
 * обновляет статы/DBG-метрики и обрабатывает команды пользователя из HUD.
 */
export function startMockTransport(): MockTransportHandle {
  const bridge = createHudBridge(createInitialMockState());
  const unsubscribeAction = bridge.onAction((action) => {
    handleMockAction(bridge, action);
  });

  const timerId = window.setInterval(() => {
    advanceMockTick(bridge);
  }, MOCK_TICK_MS);

  return {
    bridge,
    stop(): void {
      window.clearInterval(timerId);
      unsubscribeAction();
    },
  };
}

/** Продвигает мок-симуляцию на один интервал: начисляет доход энергии, очки и тики. */
function advanceMockTick(bridge: HudBridge): void {
  const state = bridge.getState();
  if (state.gameOver !== null) {
    return;
  }

  const dtSec = MOCK_TICK_MS / 1000;
  const nextEnergy = Math.round(state.stats.energy + state.stats.energyIncome * dtSec);
  const updated = withUpdatedEnergy(state, nextEnergy, state.selection);

  bridge.publishState({
    ...updated,
    stats: {
      ...updated.stats,
      score: state.stats.score + 1,
      dbg: {
        ...state.stats.dbg,
        tick: state.stats.dbg.tick + 4,
      },
    },
  });
}

/** Обрабатывает команды HUD и синхронно обновляет мок-состояние. */
function handleMockAction(bridge: HudBridge, action: HudAction): void {
  const state = bridge.getState();

  switch (action.type) {
    case "select_tool": {
      const nextSelection =
        action.tool === "barracks"
          ? createMockBarracksSelection()
          : action.tool === "turret"
            ? createMockTurretSelection()
            : state.selection;
      const updated = withUpdatedEnergy(state, state.stats.energy, nextSelection);
      bridge.publishState({
        ...updated,
        toolbar: {
          ...state.toolbar,
          activeTool: action.tool,
        },
      });
      return;
    }

    case "upgrade_hq": {
      const cost = state.stats.hqUpgradeCost;
      if (cost === null || state.stats.energy < cost) {
        return;
      }
      const nextEnergy = state.stats.energy - cost;
      const nextLevel = state.stats.hqLevel + 1;
      const nextCost = nextLevel < 5 ? cost + 150 : null;
      const nextCap = state.stats.energyCap + 200;
      const nextState: HudState = {
        ...state,
        stats: {
          ...state.stats,
          energyCap: nextCap,
          hqLevel: nextLevel,
          hqUpgradeCost: nextCost,
        },
      };
      bridge.publishState(withUpdatedEnergy(nextState, nextEnergy, state.selection));
      return;
    }

    case "tactical": {
      const tactical = state.toolbar.tactical;
      if (action.button === "auto_reinforce") {
        bridge.publishState({
          ...state,
          toolbar: {
            ...state.toolbar,
            tactical: { ...tactical, autoReinforce: !tactical.autoReinforce },
          },
        });
        return;
      }
      if (action.button === "recall_home") {
        bridge.publishState({
          ...state,
          toolbar: {
            ...state.toolbar,
            tactical: {
              ...tactical,
              cameraContext: "base",
              dronesDisabled: true,
              recallDisabled: true,
            },
          },
        });
        return;
      }
      if (action.button === "drones" && tactical.dronesDisabled) {
        return;
      }
      bridge.publishState({
        ...state,
        toolbar: {
          ...state.toolbar,
          tactical: { ...tactical, cameraContext: action.button },
        },
      });
      return;
    }

    case "dismiss_selection": {
      bridge.publishState({ ...state, selection: null });
      return;
    }

    case "respawn": {
      bridge.publishState(createInitialMockState());
      return;
    }

    default: {
      const nextState = applySelectionAction(state, action);
      if (nextState !== state) {
        bridge.publishState(nextState);
      }
    }
  }
}

/** Пересчитывает энергию и зависимые флаги доступности в статах и карточке выделения. */
function withUpdatedEnergy(
  state: HudState,
  energy: number,
  selection: HudSelectionState | null,
): HudState {
  const hqCost = state.stats.hqUpgradeCost;
  const nextSelection: HudSelectionState | null =
    selection === null
      ? null
      : {
          ...selection,
          canUpgrade: selection.upgradeCost !== null && energy >= selection.upgradeCost,
          canRepair: selection.repairCost !== null && energy >= selection.repairCost,
        };

  return {
    ...state,
    stats: {
      ...state.stats,
      energy,
      isOvercap: energy > state.stats.energyCap,
      canUpgradeHq: hqCost !== null && energy >= hqCost,
    },
    selection: nextSelection,
  };
}

/** Применяет команды карточки выделенного здания (апгрейд, ремонт, продажа, режимы). */
function applySelectionAction(state: HudState, action: HudAction): HudState {
  const selection = state.selection;
  if (selection === null) {
    return state;
  }

  switch (action.type) {
    case "selection_upgrade": {
      const cost = selection.upgradeCost;
      if (
        selection.entityId !== action.entityId ||
        !selection.canUpgrade ||
        cost === null ||
        state.stats.energy < cost
      ) {
        return state;
      }
      const nextLevel = selection.level + 1;
      const nextSelection: HudSelectionState = {
        ...selection,
        level: nextLevel,
        maxHp: selection.maxHp + 120,
        hp: selection.hp + 120,
        upgradeCost: nextLevel < 5 ? cost + 80 : null,
      };
      return withUpdatedEnergy(state, state.stats.energy - cost, nextSelection);
    }

    case "selection_repair": {
      const cost = selection.repairCost;
      if (
        selection.entityId !== action.entityId ||
        !selection.canRepair ||
        cost === null ||
        state.stats.energy < cost
      ) {
        return state;
      }
      const nextSelection: HudSelectionState = {
        ...selection,
        hp: selection.maxHp,
        repairCost: null,
        canRepair: false,
      };
      return withUpdatedEnergy(state, state.stats.energy - cost, nextSelection);
    }

    case "selection_sell": {
      if (selection.entityId !== action.entityId || !selection.canSell) {
        return state;
      }
      return withUpdatedEnergy(state, state.stats.energy + selection.sellRefund, null);
    }

    case "set_turret_mode": {
      if (selection.entityId !== action.entityId || selection.kind !== "turret") {
        return state;
      }
      return { ...state, selection: { ...selection, turretMode: action.mode } };
    }

    case "toggle_barracks_pause": {
      if (selection.entityId !== action.entityId || selection.barracks === undefined) {
        return state;
      }
      return {
        ...state,
        selection: {
          ...selection,
          barracks: { ...selection.barracks, paused: !selection.barracks.paused },
        },
      };
    }

    case "set_barracks_drone": {
      if (selection.entityId !== action.entityId || selection.barracks === undefined) {
        return state;
      }
      return {
        ...state,
        selection: {
          ...selection,
          barracks: { ...selection.barracks, droneType: action.droneType },
        },
      };
    }

    default:
      return state;
  }
}

/** Создаёт мок-карточку Турели. */
function createMockTurretSelection(): HudSelectionState {
  return {
    entityId: 101,
    kind: "turret",
    level: 2,
    hp: 210,
    maxHp: 280,
    upgradeCost: 160,
    canUpgrade: true,
    repairCost: 25,
    canRepair: true,
    sellRefund: 95,
    canSell: true,
    turretMode: "autocannon",
  };
}

/** Создаёт мок-карточку Казармы для проверки паузы и 3 типов дронов. */
function createMockBarracksSelection(): HudSelectionState {
  return {
    entityId: 102,
    kind: "barracks",
    level: 1,
    hp: 240,
    maxHp: 320,
    upgradeCost: 140,
    canUpgrade: true,
    repairCost: 20,
    canRepair: true,
    sellRefund: 75,
    canSell: true,
    barracks: {
      paused: false,
      droneType: "raider",
    },
  };
}

/** Формирует стартовый набор тестовых данных для `?mock=1`. */
function createInitialMockState(): HudState {
  return {
    stats: {
      energy: 320,
      energyCap: 600,
      energyIncome: 18,
      isOvercap: false,
      essence: 45,
      score: 1420,
      supplyUsed: 6,
      supplyCap: 12,
      hqLevel: 2,
      hqUpgradeCost: 300,
      canUpgradeHq: true,
      dbg: {
        fps: 60,
        tps: 20,
        pingMs: 32,
        cmdAckMs: 41,
        tick: 1280,
        entitiesCount: 24,
      },
    },
    toolbar: {
      activeTool: null,
      tactical: {
        cameraContext: "base",
        dronesDisabled: false,
        autoReinforce: true,
        recallDisabled: false,
      },
    },
    selection: createMockTurretSelection(),
    leaderboard: [
      { id: 1, name: "Hive_Alpha", score: 2840, isSelf: false },
      { id: 2, name: "You (Mock)", score: 1420, isSelf: true },
      { id: 3, name: "Bot_Raider", score: 910, isSelf: false },
    ],
    gameOver: null,
  };
}
