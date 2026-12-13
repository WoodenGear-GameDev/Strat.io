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
  const nextTick = state.stats.dbg.tick + 4;
  const hqCost = state.stats.hqUpgradeCost;

  bridge.publishState({
    ...state,
    stats: {
      ...state.stats,
      energy: nextEnergy,
      isOvercap: nextEnergy > state.stats.energyCap,
      score: state.stats.score + 1,
      canUpgradeHq: hqCost !== null && nextEnergy >= hqCost,
      dbg: {
        ...state.stats.dbg,
        tick: nextTick,
      },
    },
  });
}

/** Обрабатывает команды HUD и синхронно обновляет мок-состояние. */
function handleMockAction(bridge: HudBridge, action: HudAction): void {
  const state = bridge.getState();

  switch (action.type) {
    case "select_tool": {
      bridge.publishState({
        ...state,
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
      bridge.publishState({
        ...state,
        stats: {
          ...state.stats,
          energy: nextEnergy,
          energyCap: state.stats.energyCap + 200,
          isOvercap: nextEnergy > state.stats.energyCap + 200,
          hqLevel: nextLevel,
          hqUpgradeCost: nextCost,
          canUpgradeHq: nextCost !== null && nextEnergy >= nextCost,
        },
      });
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
      const nextSelection = applySelectionAction(state.selection, action);
      if (nextSelection !== state.selection) {
        bridge.publishState({ ...state, selection: nextSelection });
      }
    }
  }
}

/** Применяет команды карточки выделенного здания (апгрейд, ремонт, продажа, режимы). */
function applySelectionAction(
  selection: HudSelectionState | null,
  action: HudAction,
): HudSelectionState | null {
  if (selection === null) {
    return null;
  }

  switch (action.type) {
    case "selection_upgrade": {
      if (selection.entityId !== action.entityId || !selection.canUpgrade) {
        return selection;
      }
      return {
        ...selection,
        level: selection.level + 1,
        maxHp: selection.maxHp + 120,
        hp: selection.hp + 120,
        upgradeCost: selection.level + 1 < 5 ? (selection.upgradeCost ?? 100) + 80 : null,
        canUpgrade: selection.level + 1 < 5,
      };
    }

    case "selection_repair": {
      if (selection.entityId !== action.entityId || !selection.canRepair) {
        return selection;
      }
      return {
        ...selection,
        hp: selection.maxHp,
        repairCost: null,
        canRepair: false,
      };
    }

    case "selection_sell": {
      if (selection.entityId !== action.entityId || !selection.canSell) {
        return selection;
      }
      return null;
    }

    case "set_turret_mode": {
      if (selection.entityId !== action.entityId || selection.kind !== "turret") {
        return selection;
      }
      return { ...selection, turretMode: action.mode };
    }

    case "toggle_barracks_pause": {
      if (selection.entityId !== action.entityId || selection.barracks === undefined) {
        return selection;
      }
      return {
        ...selection,
        barracks: { ...selection.barracks, paused: !selection.barracks.paused },
      };
    }

    case "set_barracks_drone": {
      if (selection.entityId !== action.entityId || selection.barracks === undefined) {
        return selection;
      }
      return {
        ...selection,
        barracks: { ...selection.barracks, droneType: action.droneType },
      };
    }

    default:
      return selection;
  }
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
    selection: {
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
    },
    leaderboard: [
      { id: 1, name: "Hive_Alpha", score: 2840, isSelf: false },
      { id: 2, name: "You (Mock)", score: 1420, isSelf: true },
      { id: 3, name: "Bot_Raider", score: 910, isSelf: false },
    ],
    gameOver: null,
  };
}
