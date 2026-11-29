import { DEFAULT_BALANCE, type BalanceConfig } from "../balance.ts";
import type { HexCoord, Point2D, Rhombus } from "../hex.ts";
import type {
  LeaderboardEntry,
  ServerMessage,
  SnapshotAttractor,
  SnapshotBuilding,
  SnapshotEssence,
  SnapshotHeat,
  SnapshotProjectile,
  SnapshotTeleport,
  SnapshotUnit,
  SnapshotZone,
} from "../protocol.ts";
import {
  getOccupiedTrisForState,
  getOpenLargeHexesForState,
  hitTestOwnBuildingForState,
  resolveBuildPreviewForState,
} from "./placement.ts";
import { EntityMotionTracker } from "./net.ts";
import {
  canUpgradeHqOf,
  collectBuildingsByKindOf,
  computeSellRefundOf,
  computeSellTrophyRefundOf,
  computeTeleportCostOf,
  dynamicBuildTrophyCostOf,
  getDroneFocusTargetOf,
  getEnergyCapOf,
  getHqBuildingOf,
  getSquadSummariesOf,
  getVisionCirclesOf,
  minRadiusForHqOf,
} from "./queries.ts";
import { applySnapshotToState, stepStateEffects } from "./snapshot.ts";
import type { AppScreenState, CameraMode, CommandTarget, InteractionMode } from "./fsm.ts";
import type {
  BuildPreview,
  MinimapFlash,
  VisionCircle,
  VisualEffect,
} from "./types.ts";

export * from "../hex.ts";
export * from "./fsm.ts";
export * from "./types.ts";

export class ClientGameState {
  balance: BalanceConfig = DEFAULT_BALANCE;
  screen: AppScreenState = { kind: "lobby", reason: "initial", conn: "idle" };
  playerId: number | null = null;
  mapRadius = DEFAULT_BALANCE.world.map_radius;
  tickRate = DEFAULT_BALANCE.world.tick_rate;

  tick = 0;
  score = 0;
  rEq = 450;
  energy = 0;
  trophies = 0;
  unitCount = 0;
  unitCap = 0;
  teleportCdSec = 0;
  pingMs = 0;

  armyMode: 0 | 1 = 0;
  rallyPoint: Point2D = { x: 0, y: 0 };
  activeSquad = 0;
  reinforceSquad = 1;
  squadOrders = new Map<number, { x: number; y: number; focusBuildingId?: number }>();
  lastSquadCentroid: Point2D | null = null;
  lastSquadCentroidSquad = 0;
  droneFreezeHold: { squad: number; x: number; y: number } | null = null;
  baseMoveTarget: Point2D | null = null;
  baseFocusBuildingId: number | null = null;

  interaction: InteractionMode = { kind: "command", touchTarget: "base" };
  camera: CameraMode = { kind: "follow_hq" };

  get cameraAnchor(): "hq" | "drones" {
    if (this.camera.kind === "follow_drones") return "drones";
    if (this.camera.kind === "fly_to" && this.camera.next === "follow_drones") return "drones";
    return "hq";
  }

  get buildKind(): number | null {
    return this.interaction.kind === "build" ? this.interaction.buildKind : null;
  }

  get actionMode(): "upgrade" | "repair" | "sell" | null {
    return this.interaction.kind === "action" ? this.interaction.action : null;
  }

  get rallySelectMode(): boolean {
    return this.interaction.kind === "command" && this.interaction.touchTarget === "drones";
  }

  get teleportSelectMode(): boolean {
    return this.interaction.kind === "teleport";
  }

  get pendingTeleport(): Point2D | null {
    return this.interaction.kind === "teleport" ? this.interaction.pendingTarget : null;
  }

  get selectedBuildingId(): number | null {
    return this.interaction.kind === "building_card" ? this.interaction.buildingId : null;
  }

  get touchCommandTarget(): CommandTarget {
    switch (this.interaction.kind) {
      case "command":
        return this.interaction.touchTarget;
      case "build":
      case "action":
      case "teleport":
      case "building_card":
        return this.interaction.prevTouchTarget;
    }
  }

  hoverWorldX = 0;
  hoverWorldY = 0;
  hasPointerHover = false;

  snapshotTime = performance.now();
  lastSnapArrivalMs = 0;
  tickIntervalMs = 1000 / Math.max(1, DEFAULT_BALANCE.world.tick_rate);
  snapExtraSec = 0;
  snapElapsedSec = 0;
  packetLossJitterMs = 0;

  zoneMotion = new EntityMotionTracker();
  unitMotion = new EntityMotionTracker();
  projectileMotion = new EntityMotionTracker();
  essenceMotion = new EntityMotionTracker();
  turretRenderAngles = new Map<number, number>();
  pendingBuildSlots = new Map<string, number>();
  pendingSoldIds = new Map<number, number>();

  playerNames = new Map<number, string>();
  hivePlayerIds = new Set<number>();
  leaderboard: LeaderboardEntry[] = [];

  prevZones = new Map<number, SnapshotZone>();
  zones = new Map<number, SnapshotZone>();

  buildingBuf = new Map<number, SnapshotBuilding>();
  buildings = new Map<number, SnapshotBuilding>();

  prevUnits = new Map<number, SnapshotUnit>();
  units = new Map<number, SnapshotUnit>();

  prevProjectiles = new Map<number, SnapshotProjectile>();
  projectiles = new Map<number, SnapshotProjectile>();
  prevEssence = new Map<number, SnapshotEssence>();
  essence = new Map<number, SnapshotEssence>();
  teleports: SnapshotTeleport[] = [];
  attractors: SnapshotAttractor[] = [];
  serverHeats: SnapshotHeat[] = [];

  effects: VisualEffect[] = [];
  buildingHitEffects = new Map<number, { startMs: number; untilMs: number }>();
  teleportFlashes: MinimapFlash[] = [];
  lastDamagedAtMs = -100_000;
  lastBaseDamagedAtMs = -100_000;
  engineHintShown = false;
  hiveHintShown = false;
  dronesWereNearBase = true;
  pendingToasts: Array<{ text: string; durationMs?: number }> = [];

  applySnapshot(msg: Extract<ServerMessage, { type: "Snapshot" }>): void {
    applySnapshotToState(this, msg);
  }

  stepEffects(dt: number): void {
    stepStateEffects(this, dt);
  }

  getHqBuilding(): SnapshotBuilding | undefined {
    return getHqBuildingOf(this);
  }

  getHqLevel(): number {
    return this.getHqBuilding()?.level ?? 1;
  }

  getOpenLargeHexes(ownerId: number | null = this.playerId): Map<string, HexCoord> {
    return getOpenLargeHexesForState(this, ownerId);
  }

  getOccupiedTris(ownerId: number | null = this.playerId, rhombuses?: Rhombus[]): Set<string> {
    return getOccupiedTrisForState(this, ownerId, rhombuses);
  }

  hitTestOwnBuilding(
    zonePos: { x: number; y: number },
    wx: number,
    wy: number,
    isTouch: boolean,
  ): number | null {
    return hitTestOwnBuildingForState(this, zonePos, wx, wy, isTouch);
  }

  markBuildSlotPending(slotKey: string, ttlMs = 350): void {
    this.pendingBuildSlots.set(slotKey, performance.now() + ttlMs);
  }

  isBuildSlotPending(slotKey: string): boolean {
    const until = this.pendingBuildSlots.get(slotKey);
    if (until === undefined) return false;
    if (performance.now() >= until) {
      this.pendingBuildSlots.delete(slotKey);
      return false;
    }
    return true;
  }

  markBuildingPendingSold(buildingId: number, ttlMs = 350): void {
    this.pendingSoldIds.set(buildingId, performance.now() + ttlMs);
  }

  isBuildingPendingSold(buildingId: number): boolean {
    const until = this.pendingSoldIds.get(buildingId);
    if (until === undefined) return false;
    if (performance.now() >= until) {
      this.pendingSoldIds.delete(buildingId);
      return false;
    }
    return true;
  }

  getZoneRenderPos(playerId: number, alpha: number, out?: Point2D): Point2D | null {
    const tracked = this.zoneMotion.sample(playerId, alpha, this.snapExtraSec, out);
    if (tracked) return tracked;
    const z = this.zones.get(playerId);
    if (!z) return null;
    const prev = this.prevZones.get(playerId);
    const x = prev ? prev.x + (z.x - prev.x) * alpha : z.x;
    const y = prev ? prev.y + (z.y - prev.y) * alpha : z.y;
    if (out) {
      out.x = x;
      out.y = y;
      return out;
    }
    return { x, y };
  }

  getUnitRenderPos(unitId: number, alpha: number, out?: Point2D): Point2D | null {
    const tracked = this.unitMotion.sample(unitId, alpha, this.snapExtraSec, out);
    if (tracked) return tracked;
    const u = this.units.get(unitId);
    if (!u) return null;
    const prev = this.prevUnits.get(unitId);
    const x = prev ? prev.x + (u.x - prev.x) * alpha : u.x;
    const y = prev ? prev.y + (u.y - prev.y) * alpha : u.y;
    if (out) {
      out.x = x;
      out.y = y;
      return out;
    }
    return { x, y };
  }

  getProjectileRenderPos(projId: number, alpha: number, out?: Point2D): Point2D | null {
    const tracked = this.projectileMotion.sample(projId, alpha, this.snapExtraSec, out);
    if (tracked) return tracked;
    const p = this.projectiles.get(projId);
    if (!p) return null;
    const prev = this.prevProjectiles.get(projId);
    const x = prev ? prev.x + (p.x - prev.x) * alpha : p.x;
    const y = prev ? prev.y + (p.y - prev.y) * alpha : p.y;
    if (out) {
      out.x = x;
      out.y = y;
      return out;
    }
    return { x, y };
  }

  getEssenceRenderPos(orbId: number, alpha: number, out?: Point2D): Point2D | null {
    const tracked = this.essenceMotion.sample(orbId, alpha, this.snapExtraSec, out);
    if (tracked) return tracked;
    const e = this.essence.get(orbId);
    if (!e) return null;
    const prev = this.prevEssence.get(orbId);
    const x = prev ? prev.x + (e.x - prev.x) * alpha : e.x;
    const y = prev ? prev.y + (e.y - prev.y) * alpha : e.y;
    if (out) {
      out.x = x;
      out.y = y;
      return out;
    }
    return { x, y };
  }

  resolveBuildPreview(
    kind: number,
    relX: number,
    relY: number,
    useExistingSnap = false,
  ): BuildPreview | null {
    return resolveBuildPreviewForState(this, kind, relX, relY, useExistingSnap);
  }

  canPlaceBuilding(kind: number, relX: number, relY: number): boolean {
    const p = this.resolveBuildPreview(kind, relX, relY, true);
    return p ? p.valid : false;
  }

  collectBuildingsByKind(kind: number): SnapshotBuilding[] {
    return collectBuildingsByKindOf(this, kind);
  }

  isInCombat(nowMs = performance.now()): boolean {
    return nowMs - this.lastDamagedAtMs < 6000;
  }

  dynamicBuildTrophyCost(kind: number, extraBeacons = 0): number {
    return dynamicBuildTrophyCostOf(this, kind, extraBeacons);
  }

  canUpgradeHq(): boolean {
    return canUpgradeHqOf(this);
  }

  computeSellRefund(b: SnapshotBuilding): number {
    return computeSellRefundOf(this, b);
  }

  computeSellTrophyRefund(b: SnapshotBuilding): number {
    return computeSellTrophyRefundOf(this, b);
  }

  getEnergyCap(): number {
    return getEnergyCapOf(this);
  }

  isHivePlayer(ownerId: number): boolean {
    if (this.hivePlayerIds.has(ownerId)) return true;
    const z = this.zones.get(ownerId);
    return z !== undefined && (z.flags & 16) !== 0;
  }

  minRadiusForHq(hqLevel: number, zoneRadius: number): number {
    return minRadiusForHqOf(this, hqLevel, zoneRadius);
  }

  getSquadSummaries(): Array<{ squad: number; count: number }> {
    return getSquadSummariesOf(this);
  }

  getDroneFocusTarget(alpha: number, commit = true): Point2D | null {
    return getDroneFocusTargetOf(this, alpha, commit);
  }

  getVisionCircles(
    alpha = 1,
    zonePositions?: Map<number, { x: number; y: number; radius: number }>,
  ): VisionCircle[] {
    return getVisionCirclesOf(this, alpha, zonePositions);
  }

  hasVisionAt(wx: number, wy: number): boolean {
    const circles = this.getVisionCircles(1);
    for (let i = 0; i < circles.length; i++) {
      const c = circles[i];
      const dx = wx - c.x;
      const dy = wy - c.y;
      if (dx * dx + dy * dy <= c.r * c.r) return true;
    }
    return false;
  }

  equilibriumRadius(): number {
    return this.rEq;
  }

  computeTeleportCost(tx: number, ty: number): number {
    return computeTeleportCostOf(this, tx, ty);
  }

  reset(): void {
    this.playerId = null;
    this.tick = 0;
    this.score = 0;
    this.rEq = 450;
    this.energy = 0;
    this.trophies = 0;
    this.teleportCdSec = 0;
    this.armyMode = 0;
    this.rallyPoint = { x: 0, y: 0 };
    this.activeSquad = 0;
    this.reinforceSquad = 1;
    this.squadOrders.clear();
    this.lastSquadCentroid = null;
    this.lastSquadCentroidSquad = 0;
    this.droneFreezeHold = null;
    this.baseMoveTarget = null;
    this.baseFocusBuildingId = null;
    this.interaction = { kind: "command", touchTarget: "base" };
    this.camera = { kind: "follow_hq" };
    this.lastSnapArrivalMs = 0;
    this.tickIntervalMs = 1000 / Math.max(1, this.tickRate);
    this.snapExtraSec = 0;
    this.snapElapsedSec = 0;
    this.packetLossJitterMs = 0;
    this.zoneMotion.clear();
    this.unitMotion.clear();
    this.projectileMotion.clear();
    this.essenceMotion.clear();
    this.turretRenderAngles.clear();
    this.pendingBuildSlots.clear();
    this.pendingSoldIds.clear();
    this.playerNames.clear();
    this.hivePlayerIds.clear();
    this.leaderboard = [];
    this.prevZones.clear();
    this.zones.clear();
    this.buildingBuf.clear();
    this.buildings.clear();
    this.prevUnits.clear();
    this.units.clear();
    this.prevProjectiles.clear();
    this.projectiles.clear();
    this.prevEssence.clear();
    this.essence.clear();
    this.teleports = [];
    this.attractors = [];
    this.serverHeats = [];
    this.effects = [];
    this.buildingHitEffects.clear();
    this.teleportFlashes = [];
    this.hasPointerHover = false;
    this.engineHintShown = false;
    this.hiveHintShown = false;
    this.dronesWereNearBase = true;
    this.pendingToasts.length = 0;
    this.lastDamagedAtMs = -100_000;
    this.lastBaseDamagedAtMs = -100_000;
  }
}
