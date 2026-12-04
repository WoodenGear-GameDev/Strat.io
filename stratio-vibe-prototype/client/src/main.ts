import { loadBalanceConfig } from "./game/balance.ts";
import { InputController } from "./game/input/controller.ts";
import { decodeServerMessage, encodeJoin, encodePing } from "./game/protocol.ts";
import { CanvasRenderer } from "./game/renderer.ts";
import { type AppScreenState, ClientGameState } from "./game/state/index.ts";
import { WsTransport } from "./transport/wsTransport.ts";
import { AccountController } from "./ui/account.ts";
import { HudController } from "./ui/hud.ts";

const ERROR_MESSAGES: Record<number, string> = {
  1: "Игрок не найден",
  2: "Недостаточно Энергии",
  3: "Стройка за пределами зоны",
  4: "Место занято другой постройкой",
  5: "Достигнут лимит построек",
  6: "Достигнут максимальный уровень",
  7: "Постройка не найдена",
  8: "Ядро нельзя продать",
  9: "Юнит ещё не открыт на этом уровне Дронов",
  11: "Гиперпрыжок уже заряжается",
  12: "Гиперпрыжок запрещён за пределы своего кольца",
  13: "Гиперпрыжок запрещён на чужую зону",
  14: "Узел доступен с Ядра Ур. 3",
  15: "Недостаточно Эссенции",
  18: "Гиперпрыжок возможен только в зоне взора (у дронов или базы)",
  19: "Здание уже ремонтируется",
};

const canvas = document.getElementById("game-canvas") as HTMLCanvasElement;
const lobbyOverlay = document.getElementById("lobby-overlay") as HTMLDivElement;
const hudOverlay = document.getElementById("hud-overlay") as HTMLDivElement;
const gameOverOverlay = document.getElementById("gameover-overlay") as HTMLDivElement;

const nameInput = document.getElementById("player-name") as HTMLInputElement;
const playBtn = document.getElementById("play-btn") as HTMLButtonElement;
const lobbyStatus = document.getElementById("lobby-status") as HTMLDivElement;

const replayBtn = document.getElementById("replay-btn") as HTMLButtonElement;
const goLobbyBtn = document.getElementById("go-lobby-btn") as HTMLButtonElement;

const state = new ClientGameState();
const renderer = new CanvasRenderer(canvas);
const transport = new WsTransport();
const account = new AccountController();
const hud = new HudController(state, transport);

const input = new InputController(canvas, state, renderer, transport, {
  onUiChange: () => hud.updateToolbarUi(),
  onToast: (text, durationMs) => hud.showToast(text, durationMs),
});
hud.bindControls({
  selectSquad: (id) => input.selectSquad(id),
  toggleBuild: (kind) => input.toggleBuild(kind),
  toggleActionMode: (mode) => input.toggleActionMode(mode),
  toggleTeleportMode: () => input.toggleTeleportMode(),
  confirmPendingAction: () => input.confirmPendingAction(),
  toggleReinforce: (id) => input.toggleReinforce(id),
  recallSquadHome: (id) => input.recallSquadHome(id),
  selectBuilding: (id) => input.selectBuilding(id),
  cancelTeleportMode: () => input.cancelTeleportMode(),
});

let tpsStartTick = 0;
let tpsStartTime = 0;
let lastSnapTime = 0;

window.addEventListener("resize", () => renderer.resize());

function getWsUrl(): string {
  const envUrl = import.meta.env.VITE_GAME_WS_URL as string | undefined;
  if (envUrl) return envUrl;
  const proto = location.protocol === "https:" ? "wss:" : "ws:";
  return `${proto}//${location.host}/ws`;
}

function setAppScreen(next: AppScreenState): void {
  state.screen = next;
  lobbyOverlay.classList.toggle("hidden", next.kind !== "lobby");
  hudOverlay.classList.toggle("hidden", next.kind !== "playing");
  gameOverOverlay.classList.toggle("hidden", next.kind !== "gameover");
  const connecting = next.kind === "lobby" && next.conn === "connecting";
  playBtn.disabled = connecting;
  replayBtn.disabled = connecting;
  if (next.kind === "lobby") {
    if (next.conn === "connecting") {
      lobbyStatus.textContent = "Подключение...";
    } else if (next.reason === "disconnected") {
      lobbyStatus.textContent = "Соединение закрыто";
    } else {
      lobbyStatus.textContent = "";
    }
  } else {
    lobbyStatus.textContent = "";
  }
}

let pendingStartTimer: number | null = null;

function scheduleMatchStart(triggerBtn?: HTMLButtonElement): void {
  if (pendingStartTimer !== null) return;
  if (state.screen.kind === "lobby" && state.screen.conn === "connecting") return;
  triggerBtn?.classList.add("launching");
  pendingStartTimer = window.setTimeout(() => {
    pendingStartTimer = null;
    triggerBtn?.classList.remove("launching");
    connectMatch();
  }, 220);
}

function connectMatch(): void {
  if (state.screen.kind === "lobby" && state.screen.conn === "connecting") return;
  account.closeAllModals();
  const reason = state.screen.kind === "lobby" ? state.screen.reason : "gameover";
  setAppScreen({ kind: "lobby", reason, conn: "connecting" });
  transport.connect(getWsUrl());
}

transport.onOpen(() => {
  lobbyStatus.textContent = "Вход в комнату...";
  const { payload, skinId } = account.getJoinPayload(nameInput.value);
  transport.send(encodeJoin(payload, skinId, 0));
});

transport.onSend((bytes) => {
  if (bytes.length > 0 && state.playerId !== null) {
    state.recordSentCommand(bytes[0]);
  }
});

transport.onMessage((bytes) => {
  const msg = decodeServerMessage(bytes);
  if (!msg) return;

  switch (msg.type) {
    case "Welcome":
      input.resetGestures();
      state.playerId = msg.playerId;
      state.mapRadius = msg.mapRadius;
      state.tickRate = msg.tickRate;
      state.nextCmdSeq = 0;
      state.pendingCmdTimes.length = 0;
      state.cmdAckMs = 0;
      hud.setCmdAck(0);
      renderer.resetCamera();
      hud.resetUiState();
      setAppScreen({ kind: "playing" });
      hud.sync();
      break;

    case "PlayerMeta":
      state.playerNames.clear();
      state.hivePlayerIds.clear();
      for (const p of msg.players) {
        state.playerNames.set(p.playerId, p.name);
        if (p.teamId === 2) {
          state.hivePlayerIds.add(p.playerId);
        }
      }
      break;

    case "MatchLeaderboard":
      state.leaderboard = msg.entries;
      hud.updateMatchLeaderboard(msg.entries);
      break;

    case "Snapshot": {
      const snapNow = performance.now();
      lastSnapTime = snapNow;
      if (tpsStartTime === 0 || msg.tick < tpsStartTick) {
        tpsStartTick = msg.tick;
        tpsStartTime = snapNow;
      } else {
        const elapsedMs = snapNow - tpsStartTime;
        if (elapsedMs >= 1000) {
          const tps = Math.round(((msg.tick - tpsStartTick) * 1000) / elapsedMs);
          hud.setTps(tps);
          tpsStartTick = msg.tick;
          tpsStartTime = snapNow;
        }
      }
      state.resolveAckedCommands(msg.ackCmdSeq, snapNow);
      state.applySnapshot(msg);
      if (state.pendingToasts.length > 0) {
        for (const t of state.pendingToasts) {
          hud.showToast(t.text, t.durationMs);
        }
        state.pendingToasts.length = 0;
      }
      hud.setCmdAck(state.cmdAckMs);
      hud.updateSnapshotStats();
      break;
    }

    case "ActionError":
      state.dropOldestPendingAction();
      if (state.playerId !== null) {
        state.zoneMotion.cancelPrediction(state.playerId);
      }
      hud.updateToolbarUi();
      hud.showToast(ERROR_MESSAGES[msg.code] ?? `Ошибка #${msg.code}`);
      break;

    case "Pong":
      state.pingMs = Math.max(0, Math.round(performance.now() - msg.clientTimeMs));
      hud.setPing(state.pingMs);
      break;

    case "GameOver":
      input.resetGestures();
      state.reset();
      tpsStartTime = 0;
      lastSnapTime = 0;
      hud.setTps(0);
      hud.resetUiState();
      hud.setGameOverStats(msg.score, msg.survivalSec, msg.kills, msg.buildingsDestroyed);
      setAppScreen({ kind: "gameover" });
      break;
  }
});

transport.onClose(() => {
  if (state.screen.kind !== "gameover") {
    input.resetGestures();
    state.reset();
    tpsStartTime = 0;
    lastSnapTime = 0;
    hud.setTps(0);
    hud.resetUiState();
    setAppScreen({
      kind: "lobby",
      reason: "disconnected",
      conn: "idle",
    });
  }
});

playBtn.addEventListener("click", () => scheduleMatchStart(playBtn));
nameInput.addEventListener("keydown", (e) => {
  if (e.key === "Enter" && state.screen.kind === "lobby") scheduleMatchStart(playBtn);
});
replayBtn.addEventListener("click", () => scheduleMatchStart(replayBtn));
goLobbyBtn.addEventListener("click", () => {
  if (pendingStartTimer !== null) {
    window.clearTimeout(pendingStartTimer);
    pendingStartTimer = null;
  }
  playBtn.classList.remove("launching");
  replayBtn.classList.remove("launching");
  hud.resetUiState();
  setAppScreen({ kind: "lobby", reason: "gameover", conn: "idle" });
});

setAppScreen({ kind: "lobby", reason: "initial", conn: "idle" });

hud.sync();

loadBalanceConfig().then((cfg) => {
  state.balance = cfg;
  hud.sync();
});

account.restoreSession();

window.setInterval(() => {
  if (state.screen.kind === "playing" && state.playerId !== null) {
    transport.send(encodePing(performance.now()));
  }
}, 2000);

let frames = 0;
let lastFpsTime = performance.now();
let lastFrameTime = performance.now();

function loop(now: number): void {
  const dt = Math.min(0.1, (now - lastFrameTime) / 1000);
  lastFrameTime = now;

  frames++;
  if (now - lastFpsTime >= 1000) {
    hud.setFps(frames);
    frames = 0;
    lastFpsTime = now;
    if (state.screen.kind === "playing" && state.playerId !== null && lastSnapTime > 0 && now - lastSnapTime > 1500) {
      hud.setTps(0);
    }
  }

  input.step(dt);
  state.stepEffects(dt);
  renderer.render(state, now);
  requestAnimationFrame(loop);
}

requestAnimationFrame(loop);
