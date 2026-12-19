/**
 * Контракт `HudBridge` (`docs/client_and_controls.md` §2):
 * изолирует DOM-слой HUD от WASM-контроллера `ClientApp`, WebSocket и PixiJS.
 */
import type { UiState } from "../renderer/types";
import type { ClientApp } from "../wasm-pkg/stratio_wasm";

/** Колбэки всех интерактивных кнопок HUD (DOM вызывает их, не зная про WASM). */
export interface HudActions {
  onBase(): void;
  onDrones(): void;
  onToggleAutoReinforce(): void;
  onRecallHome(): void;
  onTeleportAim(): void;
  onConfirmTeleport(): void;
  onCancelTeleport(): void;
  onSelectTool(code: number): void;
  onUpgradeHq(): void;
  onCardUpgrade(): void;
  onCardRepair(): void;
  onCardSell(): void;
  onToggleBarracksPause(): void;
  onSetBarracksDrone(kind: number): void;
  onSetTurretMode(mode: number): void;
  onRespawn(): void;
  onGoLobby?: () => void;
  onRegisterFromGameOver?: () => void;
  isGuest?: () => boolean;
}

/** Тонкий мост обновления DOM-панели по готовому DTO `UiState` из Rust. */
export interface HudBridge {
  sync(state: UiState): void;
}

/** Собирает реализацию `HudActions` поверх `ClientApp` и транспорта. */
export function createWasmHudActions(
  engine: ClientApp,
  flushOutgoing: () => void,
  syncNow: () => void,
  extra?: Partial<Pick<HudActions, "onGoLobby" | "onRegisterFromGameOver" | "isGuest">>,
): HudActions {
  const afterMutation = (changed: boolean): void => {
    if (!changed) {
      return;
    }
    flushOutgoing();
    syncNow();
  };

  return {
    onBase: () => {
      engine.btn_base();
      flushOutgoing();
      syncNow();
    },
    onDrones: () => {
      engine.btn_drones();
      syncNow();
    },
    onToggleAutoReinforce: () => {
      engine.btn_toggle_auto_reinforce();
      flushOutgoing();
      syncNow();
    },
    onRecallHome: () => {
      engine.btn_recall_home();
      flushOutgoing();
      syncNow();
    },
    onTeleportAim: () => {
      engine.btn_teleport_aim();
      syncNow();
    },
    onConfirmTeleport: () => {
      afterMutation(engine.confirm_teleport());
    },
    onCancelTeleport: () => {
      engine.cancel_teleport();
      syncNow();
    },
    onSelectTool: (code) => {
      engine.select_tool_code(code);
      syncNow();
    },
    onUpgradeHq: () => {
      afterMutation(engine.btn_upgrade_hq());
    },
    onCardUpgrade: () => {
      afterMutation(engine.card_upgrade());
    },
    onCardRepair: () => {
      afterMutation(engine.card_repair());
    },
    onCardSell: () => {
      afterMutation(engine.card_sell());
    },
    onToggleBarracksPause: () => {
      afterMutation(engine.toggle_selected_barracks_pause());
    },
    onSetBarracksDrone: (kind) => {
      afterMutation(engine.set_selected_barracks_drone(kind));
    },
    onSetTurretMode: (mode) => {
      afterMutation(engine.set_selected_turret_mode(mode));
    },
    onRespawn: () => window.location.reload(),
    ...extra,
  };
}
