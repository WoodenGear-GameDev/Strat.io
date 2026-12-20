/**
 * Контракт `HudBridge` (`docs/client_and_controls.md` §2):
 * изолирует DOM-слой HUD от WASM-контроллера `ClientApp`, WebSocket и PixiJS.
 */
import type { ClientApp, UiState } from "../wasm-pkg/stratio_wasm";

export type { UiState };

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
  extra?: Partial<Pick<HudActions, "onRespawn" | "onGoLobby" | "onRegisterFromGameOver" | "isGuest">>,
): HudActions {
  const act = (fn: () => void, flush = false) => () => {
    fn();
    if (flush) {
      flushOutgoing();
    }
    syncNow();
  };
  const mut = (fn: () => boolean) => () => {
    if (fn()) {
      flushOutgoing();
      syncNow();
    }
  };

  return {
    onBase: act(() => engine.btn_base(), true),
    onDrones: act(() => engine.btn_drones()),
    onToggleAutoReinforce: act(() => engine.btn_toggle_auto_reinforce(), true),
    onRecallHome: act(() => engine.btn_recall_home(), true),
    onTeleportAim: act(() => engine.btn_teleport_aim()),
    onConfirmTeleport: mut(() => engine.confirm_teleport()),
    onCancelTeleport: act(() => engine.cancel_teleport()),
    onSelectTool: (code) => {
      engine.select_tool_code(code);
      syncNow();
    },
    onUpgradeHq: mut(() => engine.btn_upgrade_hq()),
    onCardUpgrade: mut(() => engine.card_upgrade()),
    onCardRepair: mut(() => engine.card_repair()),
    onCardSell: mut(() => engine.card_sell()),
    onToggleBarracksPause: mut(() => engine.toggle_selected_barracks_pause()),
    onSetBarracksDrone: (kind) => mut(() => engine.set_selected_barracks_drone(kind))(),
    onSetTurretMode: (mode) => mut(() => engine.set_selected_turret_mode(mode))(),
    onRespawn: () => window.location.reload(),
    ...extra,
  };
}
