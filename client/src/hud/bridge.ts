/**
 * Контракт `HudBridge` и 5-битной `dirty_mask` между WASM/транспортом (Dev 1) и DOM-HUD (Dev 2).
 * Опирается на `docs/client_and_controls.md` §2–3 и `docs/roadmap.md` §0.
 */

/** Биты 5-битной маски обновлений HUD (`u8` в `stratio-wasm`). */
export const HUD_DIRTY_STATS = 1 << 0;
export const HUD_DIRTY_TOOLBAR = 1 << 1;
export const HUD_DIRTY_SELECTION = 1 << 2;
export const HUD_DIRTY_LEADERBOARD = 1 << 3;
export const HUD_DIRTY_SCREEN = 1 << 4;

/** Фиксированные смещения плоского буфера `HUD_STATS` (числа без JSON). */
export const enum HudStatsIndex {
  Energy = 0,
  EnergyCap = 1,
  IncomePerSec = 2,
  Essence = 3,
  Score = 4,
  SupplyUsed = 5,
  SupplyCap = 6,
  HqLevel = 7,
  PingMs = 8,
  Fps = 9,
  Tps = 10,
  CmdAckMs = 11,
  ServerTick = 12,
  EntityCount = 13,
  Length = 14,
}

export type HudTool =
  | "none"
  | "build_generator"
  | "build_turret"
  | "build_barracks"
  | "build_node"
  | "build_engine"
  | "upgrade"
  | "repair"
  | "sell"
  | "base_move"
  | "teleport_aim";

export type HudContext = "base" | "drones";

export interface HudToolbarState {
  activeTool: HudTool;
  context: HudContext;
  dronesButtonEnabled: boolean;
  recallButtonEnabled: boolean;
  autoReinforce: boolean;
  /** Битовая маска доступности кнопок по порогам ресурсов. */
  affordMask: number;
  /** Короткое сообщение при `ActionError` (пустая строка, если нет). */
  toast: string;
}

export interface HudSelectionState {
  visible: boolean;
  kind: number;
  level: number;
  hp: number;
  maxHp: number;
  canUpgrade: boolean;
  canRepair: boolean;
  canSell: boolean;
  /** Режим Турели: `0` Автопушка, `1` Плазма, `2` Осадная. */
  turretMode: 0 | 1 | 2;
  /** Настройки Казармы: пауза и выбранный тип дрона (`0` Рейдер, `1` Стрелок, `2` Титан). */
  barracksPaused: boolean;
  barracksDroneKind: 0 | 1 | 2;
}

export interface HudLeaderboardEntry {
  nickname: string;
  colorId: number;
  score: number;
  isSelf: boolean;
}

export type HudScreenKind = "lobby" | "ingame" | "gameover";

export interface HudGameOverStats {
  score: number;
  survivalSec: number;
  kills: number;
  buildingsDestroyed: number;
  reason: string;
  isGuest: boolean;
}

export interface HudScreenState {
  kind: HudScreenKind;
  gameOver: HudGameOverStats | null;
}

/** Снимок данных, передаваемый из WASM или `?mock=1` в слой DOM-HUD. */
export interface HudFrameData {
  dirtyMask: number;
  modeLabel: string;
  stats: Float32Array;
  toolbar: HudToolbarState;
  selection: HudSelectionState;
  leaderboard: readonly HudLeaderboardEntry[];
  screen: HudScreenState;
}

/** Действия, которые DOM-HUD отправляет обратно в WASM или `?mock=1`. */
export interface HudActions {
  selectTool(tool: HudTool): void;
  selectContext(ctx: HudContext): void;
  toggleAutoReinforce(): void;
  recallHome(): void;
  quickUpgradeHq(): void;
  upgradeSelected(): void;
  repairSelected(): void;
  sellSelected(): void;
  setTurretMode(mode: 0 | 1 | 2): void;
  setBarracksMode(paused: boolean, droneKind: 0 | 1 | 2): void;
}

export type HudListener = (frame: HudFrameData) => void;

/**
 * Узкий мост между ядром клиента и интерфейсом.
 * Dev 1 вызывает `publish(frame)`, Dev 2 подписывается через `subscribe(listener)` и вызывает `actions`.
 */
export class HudBridge {
  private readonly listeners = new Set<HudListener>();
  private actions: HudActions;

  constructor(initialActions: HudActions) {
    this.actions = initialActions;
  }

  /** Заменяет обработчики команд (например, при переключении с mock на реальный WASM). */
  setActions(actions: HudActions): void {
    this.actions = actions;
  }

  /** Возвращает текущие обработчики команд для кнопок HUD. */
  getActions(): HudActions {
    return this.actions;
  }

  /** Подписывает DOM-HUD на обновления по `dirtyMask`. */
  subscribe(listener: HudListener): () => void {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  }

  /** Уведомляет подписчиков только если поднялся хотя бы один бит `dirtyMask`. */
  publish(frame: HudFrameData): void {
    if (frame.dirtyMask === 0) return;
    for (const listener of this.listeners) {
      listener(frame);
    }
  }
}

/** Заглушка обработчиков по умолчанию (до подключения WASM или mock). */
export function createNoopHudActions(): HudActions {
  const noop = () => {};
  return {
    selectTool: noop,
    selectContext: noop,
    toggleAutoReinforce: noop,
    recallHome: noop,
    quickUpgradeHq: noop,
    upgradeSelected: noop,
    repairSelected: noop,
    sellSelected: noop,
    setTurretMode: noop,
    setBarracksMode: noop,
  };
}
