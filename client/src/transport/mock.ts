/**
 * Автономный режим `?mock=1` (`docs/client_and_controls.md` §1, `docs/roadmap.md` §0).
 * Подаёт тестовые числа `HUD_STATS` и события тулбара в `HudBridge` без Rust и серверов.
 */

import {
  HUD_DIRTY_STATS,
  HUD_DIRTY_TOOLBAR,
  HudBridge,
  HudFrameData,
  HudStatsIndex,
  createNoopHudActions,
} from "../hud/bridge";

/** Запускает цикл генерации тестовых обновлений HUD для режима `?mock=1`. */
export function startMockTransport(bridge: HudBridge): () => void {
  const stats = new Float32Array(HudStatsIndex.Length);
  stats[HudStatsIndex.Energy] = 140;
  stats[HudStatsIndex.EnergyCap] = 400;
  stats[HudStatsIndex.IncomePerSec] = 12;
  stats[HudStatsIndex.Essence] = 85;
  stats[HudStatsIndex.Score] = 0;
  stats[HudStatsIndex.SupplyUsed] = 3;
  stats[HudStatsIndex.SupplyCap] = 9;
  stats[HudStatsIndex.HqLevel] = 1;
  stats[HudStatsIndex.PingMs] = 28;
  stats[HudStatsIndex.Fps] = 60;
  stats[HudStatsIndex.Tps] = 20;
  stats[HudStatsIndex.CmdAckMs] = 32;
  stats[HudStatsIndex.ServerTick] = 0;
  stats[HudStatsIndex.EntityCount] = 14;

  const toolbar = {
    activeTool: "none" as const,
    context: "base" as const,
    dronesButtonEnabled: true,
    recallButtonEnabled: true,
    autoReinforce: false,
    affordMask: 0xff,
    toast: "",
  };

  const frame: HudFrameData = {
    dirtyMask: HUD_DIRTY_STATS | HUD_DIRTY_TOOLBAR,
    modeLabel: "MOCK (?mock=1)",
    stats,
    toolbar,
    selection: {
      visible: false,
      kind: 0,
      level: 1,
      hp: 100,
      maxHp: 100,
      canUpgrade: false,
      canRepair: false,
      canSell: false,
      turretMode: 0,
      barracksPaused: false,
      barracksDroneKind: 0,
    },
    leaderboard: [],
    screen: { kind: "ingame", gameOver: null },
  };

  const baseActions = createNoopHudActions();
  bridge.setActions({
    ...baseActions,
    toggleAutoReinforce() {
      toolbar.autoReinforce = !toolbar.autoReinforce;
      frame.dirtyMask = HUD_DIRTY_TOOLBAR;
      bridge.publish(frame);
    },
    quickUpgradeHq() {
      const nextLvl = stats[HudStatsIndex.HqLevel] >= 3 ? 1 : stats[HudStatsIndex.HqLevel] + 1;
      stats[HudStatsIndex.HqLevel] = nextLvl;
      frame.dirtyMask = HUD_DIRTY_STATS;
      bridge.publish(frame);
    },
    recallHome() {
      toolbar.context = "base";
      toolbar.recallButtonEnabled = false;
      frame.dirtyMask = HUD_DIRTY_TOOLBAR;
      bridge.publish(frame);
    },
  });

  // Первичная отрисовка сразу при старте.
  bridge.publish(frame);

  // Обновление тестовых цифр `HUD_STATS` (до 10 Гц, здесь 4 Гц для наглядности).
  const timerId = window.setInterval(() => {
    const dtSec = 0.25;
    stats[HudStatsIndex.Energy] = Math.min(
      stats[HudStatsIndex.EnergyCap],
      stats[HudStatsIndex.Energy] + stats[HudStatsIndex.IncomePerSec] * dtSec,
    );
    stats[HudStatsIndex.Score] += 5;
    stats[HudStatsIndex.ServerTick] += 5;
    frame.dirtyMask = HUD_DIRTY_STATS;
    bridge.publish(frame);
  }, 250);

  return () => {
    window.clearInterval(timerId);
  };
}
