/**
 * Контракт `HudBridge` между игровым движком/транспортом (Dev 1) и DOM-HUD (Dev 2).
 * Опирается на docs/client_and_controls.md §2 и docs/roadmap.md (Этап B.1).
 */

/** Идентификаторы инструментов нижней/боковой панели и быстрых команд. */
export type HudToolId =
  | "generator"
  | "turret"
  | "barracks"
  | "node"
  | "engine"
  | "upgrade"
  | "repair"
  | "sell"
  | "teleport";

/** Типы зданий, которые могут попасть в карточку выделения. */
export type HudBuildingKind = "hq" | "generator" | "turret" | "barracks" | "node" | "engine";

/** Три боевых режима Турели. */
export type TurretMode = "autocannon" | "plasma" | "siege";

/** Три типа дронов, производимых Казармой. */
export type DroneType = "raider" | "gunner" | "titan";

/** Два разрешённых контекста камеры и тактического ввода. */
export type CameraContext = "base" | "drones";

/** Идентификаторы 4 нижних тактических кнопок. */
export type TacticalButtonId = "base" | "drones" | "auto_reinforce" | "recall_home";

/** Технические метрики для складной панели `DBG`. */
export interface HudDbgMetrics {
  readonly fps: number;
  readonly tps: number;
  readonly pingMs: number;
  readonly cmdAckMs: number;
  readonly tick: number;
  readonly entitiesCount: number;
}

/** Состояние верхней полосы статов и кнопки быстрого апа Ядра. */
export interface HudStatsState {
  readonly energy: number;
  readonly energyCap: number;
  readonly energyIncome: number;
  readonly isOvercap: boolean;
  readonly essence: number;
  readonly score: number;
  readonly supplyUsed: number;
  readonly supplyCap: number;
  readonly hqLevel: number;
  readonly hqUpgradeCost: number | null;
  readonly canUpgradeHq: boolean;
  readonly dbg: HudDbgMetrics;
}

/** Состояние 4 нижних тактических кнопок. */
export interface HudTacticalState {
  readonly cameraContext: CameraContext;
  readonly dronesDisabled: boolean;
  readonly autoReinforce: boolean;
  readonly recallDisabled: boolean;
}

/** Состояние панели инструментов и тактического блока. */
export interface HudToolbarState {
  readonly activeTool: HudToolId | null;
  readonly tactical: HudTacticalState;
}

/** Контекстные настройки выделенной Казармы. */
export interface HudBarracksState {
  readonly paused: boolean;
  readonly droneType: DroneType;
}

/** Состояние карточки выделенного здания. */
export interface HudSelectionState {
  readonly entityId: number;
  readonly kind: HudBuildingKind;
  readonly level: number;
  readonly hp: number;
  readonly maxHp: number;
  readonly upgradeCost: number | null;
  readonly canUpgrade: boolean;
  readonly repairCost: number | null;
  readonly canRepair: boolean;
  readonly sellRefund: number;
  readonly canSell: boolean;
  readonly turretMode?: TurretMode;
  readonly barracks?: HudBarracksState;
}

/** Строка таблицы лидерборда текущего матча. */
export interface HudLeaderboardEntry {
  readonly id: number;
  readonly name: string;
  readonly score: number;
  readonly isSelf: boolean;
}

/** Данные экрана итогов матча (`GameOver`). */
export interface HudGameOverState {
  readonly score: number;
  readonly survivalSec: number;
  readonly kills: number;
  readonly buildingsDestroyed: number;
  readonly reason: string;
  readonly isGuest: boolean;
}

/** Полный снимок состояния, который движок или мок публикует в HUD. */
export interface HudState {
  readonly stats: HudStatsState;
  readonly toolbar: HudToolbarState;
  readonly selection: HudSelectionState | null;
  readonly leaderboard: readonly HudLeaderboardEntry[];
  readonly gameOver: HudGameOverState | null;
}

/** Команды, которые HUD отправляет в движок или мок-транспорт. */
export type HudAction =
  | { readonly type: "select_tool"; readonly tool: HudToolId | null }
  | { readonly type: "upgrade_hq" }
  | { readonly type: "tactical"; readonly button: TacticalButtonId }
  | { readonly type: "selection_upgrade"; readonly entityId: number }
  | { readonly type: "selection_repair"; readonly entityId: number }
  | { readonly type: "selection_sell"; readonly entityId: number }
  | { readonly type: "set_turret_mode"; readonly entityId: number; readonly mode: TurretMode }
  | { readonly type: "toggle_barracks_pause"; readonly entityId: number }
  | { readonly type: "set_barracks_drone"; readonly entityId: number; readonly droneType: DroneType }
  | { readonly type: "dismiss_selection" }
  | { readonly type: "respawn" };

/** Коллбэк подписки на обновления состояния HUD. */
export type HudStateListener = (state: HudState) => void;

/** Коллбэк обработки команд от HUD. */
export type HudActionHandler = (action: HudAction) => void;

/** Двусторонний мост: движок публикует `HudState`, HUD отправляет `HudAction`. */
export interface HudBridge {
  getState(): HudState;
  publishState(nextState: HudState): void;
  subscribe(listener: HudStateListener): () => void;
  dispatch(action: HudAction): void;
  onAction(handler: HudActionHandler): () => void;
}

/**
 * Создаёт экземпляр `HudBridge` с начальным состоянием.
 * Подписчики состояния и обработчики команд хранятся в `Set`, чтобы отписка была безопасной.
 */
export function createHudBridge(initialState: HudState): HudBridge {
  let currentState = initialState;
  const stateListeners = new Set<HudStateListener>();
  const actionHandlers = new Set<HudActionHandler>();

  return {
    getState(): HudState {
      return currentState;
    },

    publishState(nextState: HudState): void {
      currentState = nextState;
      for (const listener of stateListeners) {
        listener(currentState);
      }
    },

    subscribe(listener: HudStateListener): () => void {
      stateListeners.add(listener);
      // Сразу отдаём текущее состояние, чтобы новый блок HUD не ждал следующего тика.
      listener(currentState);
      return () => {
        stateListeners.delete(listener);
      };
    },

    dispatch(action: HudAction): void {
      for (const handler of actionHandlers) {
        handler(action);
      }
    },

    onAction(handler: HudActionHandler): () => void {
      actionHandlers.add(handler);
      return () => {
        actionHandlers.delete(handler);
      };
    },
  };
}
