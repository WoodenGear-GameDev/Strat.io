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
import { EntityMotionTracker, isSeqAcked } from "./net.ts";
import {
  getEffectiveEnergyOf,
  getEffectiveTrophiesOf,
  pruneExpiredPendingCmds,
  stepClientPredictions,
  type PendingCmdAction,
  type PendingCmdEntry,
} from "./prediction.ts";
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
  getVisionCirclesOf,
  minRadiusForHqOf,
  validateTeleportTargetOf,
} from "./queries.ts";
import { applySnapshotToState, stepStateEffects } from "./snapshot.ts";
import type {
  AppScreenState,
  BuildPreview,
  CameraMode,
  CommandTarget,
  DroneOrder,
  InteractionMode,
  MinimapFlash,
  TeleportValidation,
  VisionCircle,
  VisualEffect,
} from "./fsm.ts";

export * from "../hex.ts";
export * from "./fsm.ts";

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
  cmdAckMs = 0;
  nextCmdSeq = 0;
  pendingCmdTimes: Array<{ seq: number; sentAt: number }> = [];

  focus: CommandTarget = "base";
  reinforceSquad = 1;
  droneOrder: DroneOrder | null = null;
  baseMoveTarget: Point2D | null = null;
  baseFocusBuildingId: number | null = null;

  interaction: InteractionMode = { kind: "command" };
  camera: CameraMode = { kind: "follow_hq" };

  hoverWorldX = 0;
  hoverWorldY = 0;
  hasPointerHover = false;
  lastTouchTapMs = -10_000;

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
  pendingActions: PendingCmdEntry[] = [];
  pendingBuildSlots = new Map<string, number>();
  pendingSoldIds = new Map<number, number>();

  playerNames = new Map<number, string>();
  hivePlayerIds = new Set<number>();
  leaderboard: LeaderboardEntry[] = [];

  zones = new Map<number, SnapshotZone>();
  buildings = new Map<number, SnapshotBuilding>();
  units = new Map<number, SnapshotUnit>();
  projectiles = new Map<number, SnapshotProjectile>();
  essence = new Map<number, SnapshotEssence>();
  teleports: SnapshotTeleport[] = [];
  attractors: SnapshotAttractor[] = [];
  serverHeats: SnapshotHeat[] = [];

  effects: VisualEffect[] = [];
  buildingHitEffects = new Map<number, { startMs: number; untilMs: number }>();
  teleportFlashes: MinimapFlash[] = [];
  lastBaseDamagedAtMs = -100_000;
  engineHintShown = false;
  hiveHintShown = false;
  pendingToasts: Array<{ text: string; durationMs?: number }> = [];

  applySnapshot(msg: Extract<ServerMessage, { type: "Snapshot" }>): void {
    applySnapshotToState(this, msg);
  }

  stepEffects(dt: number): void {
    stepClientPredictions(this, dt, performance.now());
    stepStateEffects(this, dt);
  }

  getHqBuilding(): SnapshotBuilding | undefined {
    return getHqBuildingOf(this);
  }

  getHqLevel(): number {
    return this.getHqBuilding()?.level ?? 1;
  }

  hasDroneForces(): boolean {
    if (this.playerId === null) return false;
    for (const u of this.units.values()) {
      if (u.ownerId === this.playerId) return true;
    }
    for (const b of this.buildings.values()) {
      if (b.ownerId === this.playerId && b.kind === 3 && b.hp > 0) return true;
    }
    return false;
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
    for (let i = 0; i < this.pendingActions.length; i++) {
      const a = this.pendingActions[i].action;
      if (a.kind === "build" && a.slotKey === slotKey) return true;
    }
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
    for (let i = 0; i < this.pendingActions.length; i++) {
      const a = this.pendingActions[i].action;
      if (a.kind === "sell" && a.buildingId === buildingId) return true;
    }
    const until = this.pendingSoldIds.get(buildingId);
    if (until === undefined) return false;
    if (performance.now() >= until) {
      this.pendingSoldIds.delete(buildingId);
      return false;
    }
    return true;
  }

  private samplePos<T extends Point2D>(
    tracker: EntityMotionTracker,
    map: Map<number, T>,
    id: number,
    alpha: number,
    out?: Point2D,
  ): Point2D | null {
    const tracked = tracker.sample(id, alpha, this.snapExtraSec, out);
    if (tracked) return tracked;
    const item = map.get(id);
    if (!item) return null;
    if (out) {
      out.x = item.x;
      out.y = item.y;
      return out;
    }
    return { x: item.x, y: item.y };
  }

  getZoneRenderPos(playerId: number, alpha: number, out?: Point2D): Point2D | null {
    return this.samplePos(this.zoneMotion, this.zones, playerId, alpha, out);
  }

  getUnitRenderPos(unitId: number, alpha: number, out?: Point2D): Point2D | null {
    return this.samplePos(this.unitMotion, this.units, unitId, alpha, out);
  }

  getProjectileRenderPos(projId: number, alpha: number, out?: Point2D): Point2D | null {
    return this.samplePos(this.projectileMotion, this.projectiles, projId, alpha, out);
  }

  getEssenceRenderPos(orbId: number, alpha: number, out?: Point2D): Point2D | null {
    return this.samplePos(this.essenceMotion, this.essence, orbId, alpha, out);
  }

  resolveBuildPreview(
    kind: number,
    relX: number,
    relY: number,
    useExistingSnap = false,
  ): BuildPreview | null {
    return resolveBuildPreviewForState(this, kind, relX, relY, useExistingSnap);
  }

  collectBuildingsByKind(kind: number): SnapshotBuilding[] {
    return collectBuildingsByKindOf(this, kind);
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

  getDroneFocusTarget(alpha: number): Point2D | null {
    return getDroneFocusTargetOf(this, alpha);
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

  computeTeleportCost(tx: number, ty: number): number {
    return computeTeleportCostOf(this, tx, ty);
  }

  validateTeleportTarget(
    tx: number,
    ty: number,
    zonePositions?: Map<number, { x: number; y: number; radius: number }>,
  ): TeleportValidation {
    return validateTeleportTargetOf(this, tx, ty, zonePositions);
  }

  recordSentCommand(opcode: number): void {
    if (
      opcode !== 0x02 &&
      opcode !== 0x03 &&
      opcode !== 0x04 &&
      opcode !== 0x05 &&
      opcode !== 0x07 &&
      opcode !== 0x0a &&
      opcode !== 0x0b &&
      opcode !== 0x0c &&
      opcode !== 0x0d
    ) {
      return;
    }
    this.nextCmdSeq = (this.nextCmdSeq + 1) & 0xffff;
    this.pendingCmdTimes.push({ seq: this.nextCmdSeq, sentAt: performance.now() });
    if (this.pendingCmdTimes.length > 64) {
      this.pendingCmdTimes.shift();
    }
  }

  attachPendingAction(action: PendingCmdAction): void {
    this.pendingActions.push({
      seq: this.nextCmdSeq,
      sentAt: performance.now(),
      action,
    });
    if (this.pendingActions.length > 48) {
      this.pendingActions.shift();
    }
  }

  dropOldestPendingAction(): void {
    if (this.pendingActions.length > 0) {
      this.pendingActions.shift();
    }
  }

  getEffectiveEnergy(): number {
    return getEffectiveEnergyOf(this);
  }

  getEffectiveTrophies(): number {
    return getEffectiveTrophiesOf(this);
  }

  getPendingUpgradeLevel(buildingId: number): number {
    let extra = 0;
    for (let i = 0; i < this.pendingActions.length; i++) {
      const a = this.pendingActions[i].action;
      if (a.kind === "upgrade" && a.buildingId === buildingId) extra++;
    }
    return extra;
  }

  hasPendingRepair(buildingId: number): boolean {
    for (let i = 0; i < this.pendingActions.length; i++) {
      const a = this.pendingActions[i].action;
      if (a.kind === "repair" && a.buildingId === buildingId) return true;
    }
    return false;
  }

  getPendingConfigMeta(buildingId: number): number | null {
    for (let i = this.pendingActions.length - 1; i >= 0; i--) {
      const a = this.pendingActions[i].action;
      if (a.kind === "configure" && a.buildingId === buildingId) return a.meta;
    }
    return null;
  }

  getPendingTeleport(): { seq: number; sentAt: number; targetX: number; targetY: number } | null {
    for (let i = this.pendingActions.length - 1; i >= 0; i--) {
      const entry = this.pendingActions[i];
      if (entry.action.kind === "teleport") {
        return {
          seq: entry.seq,
          sentAt: entry.sentAt,
          targetX: entry.action.targetX,
          targetY: entry.action.targetY,
        };
      }
    }
    return null;
  }

  resolveAckedCommands(ackSeq: number, now: number): void {
    if (this.pendingCmdTimes.length > 0) {
      let writeIdx = 0;
      for (let i = 0; i < this.pendingCmdTimes.length; i++) {
        const item = this.pendingCmdTimes[i];
        if (isSeqAcked(ackSeq, item.seq)) {
          this.cmdAckMs = Math.max(0, Math.round(now - item.sentAt));
        } else {
          this.pendingCmdTimes[writeIdx++] = item;
        }
      }
      this.pendingCmdTimes.length = writeIdx;
    }
    if (this.pendingActions.length > 0) {
      let writeIdx = 0;
      for (let i = 0; i < this.pendingActions.length; i++) {
        const item = this.pendingActions[i];
        if (!isSeqAcked(ackSeq, item.seq)) {
          this.pendingActions[writeIdx++] = item;
        }
      }
      this.pendingActions.length = writeIdx;
      pruneExpiredPendingCmds(this, now);
    }
  }

  reset(): void {
    this.playerId = null;
    this.tick = 0;
    this.score = 0;
    this.rEq = 450;
    this.energy = 0;
    this.trophies = 0;
    this.teleportCdSec = 0;
    this.cmdAckMs = 0;
    this.nextCmdSeq = 0;
    this.pendingCmdTimes.length = 0;
    this.focus = "base";
    this.reinforceSquad = 1;
    this.droneOrder = null;
    this.baseMoveTarget = null;
    this.baseFocusBuildingId = null;
    this.interaction = { kind: "command" };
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
    this.pendingActions.length = 0;
    this.pendingBuildSlots.clear();
    this.pendingSoldIds.clear();
    this.playerNames.clear();
    this.hivePlayerIds.clear();
    this.leaderboard = [];
    this.zones.clear();
    this.buildings.clear();
    this.units.clear();
    this.projectiles.clear();
    this.essence.clear();
    this.teleports = [];
    this.attractors = [];
    this.serverHeats = [];
    this.effects = [];
    this.buildingHitEffects.clear();
    this.teleportFlashes = [];
    this.hasPointerHover = false;
    this.lastTouchTapMs = -10_000;
    this.engineHintShown = false;
    this.hiveHintShown = false;
    this.pendingToasts.length = 0;
    this.lastBaseDamagedAtMs = -100_000;
  }
}
