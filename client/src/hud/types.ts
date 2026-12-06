export enum HudActionCode {
  SelectTool = 1,
  ToggleAutoReinforce = 2,
  UpgradeSelected = 3,
  RepairSelected = 4,
  SellSelected = 5,
  SendSquad = 6,
  RecallSquad = 7,
  Respawn = 8,
}

export enum HudTool {
  Select = 0,
  Generator = 1,
  Turret = 2,
  Barracks = 3,
  Upgrade = 4,
  Repair = 5,
  Sell = 6,
}

export type BuildingKind = "core" | "generator" | "turret" | "barracks";

export interface SelectedBuildingState {
  id: number;
  kind: BuildingKind;
  level: number;
  maxLevel: number;
  hp: number;
  maxHp: number;
  isPaused: boolean;
  upgradeCost: number | null;
  sellRefund: number | null;
  canRepair: boolean;
}

export interface GameOverState {
  killerName: string;
  survivalSec: number;
  score: number;
  modulesBuilt: number;
  dronesKilled: number;
}

export interface MatchLeaderboardEntry {
  name: string;
  score: number;
  isSelf?: boolean;
}

export interface HudState {
  energy: number;
  energyCap: number;
  energyIncome: number;
  isOvercap: boolean;
  score: number;
  fps: number;
  rttMs: number;
  activeTool: HudTool;
  autoReinforce: boolean;
  squadCount: number;
  squadCap: number;
  selected: SelectedBuildingState | null;
  gameOver: GameOverState | null;
  matchLeaderboard?: readonly MatchLeaderboardEntry[];
}

export type OnHudAction = (actionCode: HudActionCode, arg: number) => void;
