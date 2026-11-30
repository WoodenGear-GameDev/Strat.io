import type { ServerMessage, SnapshotBuilding, SnapshotUnit, SnapshotZone } from "../protocol.ts";
import type { ClientGameState } from "./index.ts";

const nextZonesScratch = new Map<number, SnapshotZone>();
const nextBuildingsScratch = new Map<number, SnapshotBuilding>();
const nextUnitsScratch = new Map<number, SnapshotUnit>();
const seenEssenceScratch = new Set<number>();

function spawnBurst(
  state: ClientGameState,
  x: number,
  y: number,
  radius: number,
  mainColor: string,
  accentColor: string,
  flashFill: string,
  sparks: number,
  scale = 1,
  overFog = false,
): void {
  state.effects.push(
    {
      x,
      y,
      radius: radius * 0.25 * scale,
      maxRadius: radius * 1.15 * scale,
      color: "#fff3c4",
      fill: flashFill,
      lineWidth: 2.6,
      alpha: 0.96,
      speed: 8.5,
      decay: 2.0,
      overFog,
    },
    {
      x,
      y,
      radius: radius * 0.3 * scale,
      maxRadius: radius * 1.9 * scale,
      color: mainColor,
      lineWidth: 4.4,
      alpha: 1.0,
      speed: 5.8,
      decay: 1.2,
      overFog,
    },
    {
      x,
      y,
      radius: radius * 0.18 * scale,
      maxRadius: radius * 1.35 * scale,
      color: accentColor,
      lineWidth: 3.0,
      alpha: 0.95,
      speed: 7.2,
      decay: 1.5,
      overFog,
    },
  );
  for (let i = 0; i < sparks; i++) {
    const ang = (i / sparks) * Math.PI * 2 + (Math.random() - 0.5) * 0.38;
    const dist = radius * scale * (0.4 + Math.random() * 0.55);
    state.effects.push({
      x: x + Math.cos(ang) * dist,
      y: y + Math.sin(ang) * dist,
      radius: 5,
      maxRadius: 24 + Math.random() * 14,
      color: i % 2 === 0 ? accentColor : mainColor,
      lineWidth: 2.2,
      alpha: 0.92,
      speed: 8.5,
      decay: 1.8,
      overFog,
    });
  }
}

export function applySnapshotToState(
  state: ClientGameState,
  msg: Extract<ServerMessage, { type: "Snapshot" }>,
): void {
  const now = performance.now();
  const baseInterval = 1000 / Math.max(1, state.tickRate);
  const tickDelta =
    state.tick > 0 && msg.tick > state.tick ? Math.min(20, msg.tick - state.tick) : 1;
  const serverDtSec = Math.max(0.02, tickDelta / Math.max(1, state.tickRate));
  if (state.lastSnapArrivalMs > 0) {
    const rawInterval = now - state.lastSnapArrivalMs;
    if (rawInterval >= 12 && rawInterval <= 900) {
      const expectedMs = baseInterval * tickDelta;
      const jitter = Math.abs(rawInterval - expectedMs);
      state.packetLossJitterMs = state.packetLossJitterMs * 0.85 + Math.min(120, jitter) * 0.15;
      // EntityMotionTracker.push() splits multi-tick drops down to 1 nominal tick,
      // so the interpolation window only needs 1 nominal tick plus a tight jitter cushion.
      const maxInterval = Math.min(95, baseInterval * 1.8);
      const targetInterval = Math.min(
        maxInterval,
        Math.max(baseInterval * 0.9, baseInterval + Math.min(25, state.packetLossJitterMs * 0.25)),
      );
      state.tickIntervalMs = state.tickIntervalMs * 0.72 + targetInterval * 0.28;
    }
  } else {
    state.tickIntervalMs = Math.max(30, Math.min(95, baseInterval));
  }
  state.lastSnapArrivalMs = now;
  state.snapshotTime = now;
  state.snapExtraSec = 0;
  state.snapElapsedSec = 0;

  // Units diff + motion tracking
  nextUnitsScratch.clear();
  state.unitMotion.beginSnapshot();
  for (const u of msg.units) {
    nextUnitsScratch.set(u.id, u);
    state.unitMotion.push(u.id, u.x, u.y, serverDtSec, tickDelta, 1250, msg.ackCmdSeq, now);
  }
  state.unitMotion.endSnapshot();
  for (const [id, oldU] of state.units) {
    if (!nextUnitsScratch.has(id)) {
      state.effects.push({
        x: oldU.x,
        y: oldU.y,
        radius: 4,
        maxRadius: 22,
        color: oldU.ownerId === state.playerId ? "#6bb8ff" : "#ff6b6b",
        alpha: 0.9,
      });
    }
  }

  // Zones diff + teleport flashes
  nextZonesScratch.clear();
  state.zoneMotion.beginSnapshot();
  for (const z of msg.zones) {
    nextZonesScratch.set(z.playerId, z);
    state.zoneMotion.push(z.playerId, z.x, z.y, serverDtSec, tickDelta, 1200, msg.ackCmdSeq, now);
    const oldZ = state.zones.get(z.playerId);
    if (oldZ && Math.hypot(z.x - oldZ.x, z.y - oldZ.y) > 220) {
      state.teleportFlashes.push(
        { x: oldZ.x, y: oldZ.y, startMs: now, untilMs: now + 6500 },
        { x: z.x, y: z.y, startMs: now, untilMs: now + 6500 },
      );
    }
  }
  state.zoneMotion.endSnapshot();

  // Buildings diff
  nextBuildingsScratch.clear();
  for (const b of msg.buildings) {
    nextBuildingsScratch.set(b.id, b);
    const oldB = state.buildings.get(b.id);
    if (!oldB) continue;
    const z = nextZonesScratch.get(b.ownerId) ?? state.zones.get(b.ownerId);
    if (oldB.hp > 0 && b.hp === 0) {
      state.buildingHitEffects.delete(b.id);
      if (b.ownerId === state.playerId) state.lastBaseDamagedAtMs = now;
      if (z) {
        state.effects.push({
          x: z.x + b.relX,
          y: z.y + b.relY,
          radius: 10,
          maxRadius: 50,
          color: "#ffb454",
          alpha: 0.98,
        });
      }
    } else if (b.hp < oldB.hp) {
      if (b.ownerId === state.playerId) state.lastBaseDamagedAtMs = now;
      state.buildingHitEffects.set(b.id, { startMs: now, untilMs: now + 220 });
      if (z) {
        for (let k = 0; k < 2; k++) {
          const ang = Math.random() * Math.PI * 2;
          const off = 8 + Math.random() * 14;
          state.effects.push({
            x: z.x + b.relX + Math.cos(ang) * off,
            y: z.y + b.relY + Math.sin(ang) * off,
            radius: 3,
            maxRadius: 16,
            color: k === 0 ? "#ffb454" : "#ff6b6b",
            alpha: 0.95,
          });
        }
      }
    } else if (oldB.repairDs > 0 && b.repairDs === 0 && b.hp > 0 && z) {
      state.effects.push({
        x: z.x + b.relX,
        y: z.y + b.relY,
        radius: 12,
        maxRadius: 34,
        color: "#81c995",
        alpha: 0.85,
      });
    }
  }

  // Collect destroyed HQ candidates before replacing state.zones/buildings/units
  const hqExplosionCandidates: Array<{
    ownerId: number;
    x: number;
    y: number;
    r: number;
    isOwn: boolean;
    isHive: boolean;
  }> = [];
  for (const [id, oldB] of state.buildings) {
    if (nextBuildingsScratch.has(id) || oldB.hp <= 0) continue;
    state.buildingHitEffects.delete(id);
    if (oldB.kind !== 0) continue;
    const z = state.zones.get(oldB.ownerId);
    if (!z) continue;
    const zoneGone = !nextZonesScratch.has(oldB.ownerId);
    const wasTeleporting = state.teleports.some((t) => t.ownerId === oldB.ownerId);
    const isOwn = oldB.ownerId === state.playerId;
    if (zoneGone && !wasTeleporting && (isOwn || oldB.hp < oldB.maxHp)) {
      hqExplosionCandidates.push({
        ownerId: oldB.ownerId,
        x: z.x + oldB.relX,
        y: z.y + oldB.relY,
        r: Math.max(95, z.radius),
        isOwn,
        isHive: state.isHivePlayer(oldB.ownerId),
      });
    }
  }

  for (const oldA of state.attractors) {
    if (oldA.hp <= 0) continue;
    if (!msg.attractors.some((a) => a.id === oldA.id && a.hp > 0)) {
      spawnBurst(
        state,
        oldA.x,
        oldA.y,
        oldA.radius,
        "#ffd166",
        "#7cf2d4",
        "rgba(255, 224, 130, 0.42)",
        10,
        2.9,
        true,
      );
    }
  }

  state.tick = msg.tick;
  state.score = msg.score;
  state.rEq = msg.rEq;
  state.energy = msg.energy;
  state.trophies = msg.trophies;
  state.unitCount = msg.unitCount;
  state.unitCap = msg.unitCap;
  state.teleportCdSec = msg.teleportCdSec;
  state.teleports = msg.teleports;
  state.attractors = msg.attractors;
  state.serverHeats = msg.heats;

  state.zones.clear();
  for (const [k, v] of nextZonesScratch) state.zones.set(k, v);
  state.buildings.clear();
  for (const [k, v] of nextBuildingsScratch) state.buildings.set(k, v);
  state.units.clear();
  for (const [k, v] of nextUnitsScratch) state.units.set(k, v);

  // Check HQ explosions against current vision circles
  if (hqExplosionCandidates.length > 0) {
    const vision = state.getVisionCircles(1);
    for (const c of hqExplosionCandidates) {
      let inView = c.isOwn;
      if (!inView) {
        for (let i = 0; i < vision.length; i++) {
          const vc = vision[i];
          const r = vc.r - 42;
          if (r > 0 && Math.hypot(c.x - vc.x, c.y - vc.y) <= r) {
            inView = true;
            break;
          }
        }
      }
      if (inView) {
        const mainColor = c.isOwn ? "#a8c7fa" : c.isHive ? "#4ade80" : "#ff6b6b";
        const accentColor = c.isOwn ? "#ffd166" : c.isHive ? "#bbf7d0" : "#ffb454";
        const flashFill = c.isOwn
          ? "rgba(168, 199, 250, 0.36)"
          : c.isHive
            ? "rgba(74, 222, 128, 0.34)"
            : "rgba(255, 130, 102, 0.38)";
        spawnBurst(state, c.x, c.y, c.r, mainColor, accentColor, flashFill, 7, 1, false);
      }
    }
  }

  // Hive shield-breach ripple
  for (const u of state.units.values()) {
    if (!state.isHivePlayer(u.ownerId)) continue;
    const prevU = state.unitMotion.prevPos(u.id);
    if (!prevU) continue;
    for (const z of state.zones.values()) {
      if ((z.flags & 1) === 0 || z.shieldU8 <= 0 || (z.flags & 16) !== 0) continue;
      const shieldR = z.radius + 18;
      if (Math.hypot(prevU.x - z.x, prevU.y - z.y) > shieldR && Math.hypot(u.x - z.x, u.y - z.y) <= shieldR) {
        const ang = Math.atan2(u.y - z.y, u.x - z.x);
        const rx = z.x + Math.cos(ang) * shieldR;
        const ry = z.y + Math.sin(ang) * shieldR;
        state.effects.push(
          {
            x: rx,
            y: ry,
            radius: 8,
            maxRadius: 56,
            color: "#4ade80",
            fill: "rgba(74, 222, 128, 0.24)",
            lineWidth: 3.4,
            alpha: 0.96,
            speed: 3.0,
            decay: 0.78,
          },
          {
            x: rx,
            y: ry,
            radius: 4,
            maxRadius: 34,
            color: "#bbf7d0",
            lineWidth: 2.4,
            alpha: 0.95,
            speed: 4.2,
            decay: 1.05,
          },
        );
      }
    }
  }

  // Track squad state, hints, and automatic Base <-> Drones camera switching
  if (state.playerId !== null) {
    let combatCount = 0;
    let hasActiveFactory = false;
    let ownEngines = 0;
    let ownGens = 0;
    for (const u of state.units.values()) {
      if (u.ownerId === state.playerId && u.squad === 1) {
        combatCount++;
      }
    }
    const hasCombatDrones = combatCount > 0;
    for (const b of state.buildings.values()) {
      if (b.ownerId !== state.playerId || b.hp <= 0) continue;
      if (b.kind === 3 && (b.meta & 0x01) === 0) hasActiveFactory = true;
      else if (b.kind === 6) ownEngines++;
      else if (b.kind === 1) ownGens++;
    }

    if (!state.engineHintShown && ownEngines > 0) {
      state.engineHintShown = true;
      state.pendingToasts.push({
        text: "Движок установлен! ПКМ — движение и фокус базы, ЛКМ — таргет дронов",
        durationMs: 5500,
      });
    }
    if (!state.hiveHintShown && state.getHqLevel() === 1) {
      const genLimit = state.balance.pve?.hive_greedy_lv1_gen_limit ?? 3;
      if (genLimit > 0 && ownGens > genLimit) {
        state.hiveHintShown = true;
        state.pendingToasts.push({
          text: "Построен 4-й генератор на Lv1 — Улей атакует (дроны Улья проходят сквозь щит!)",
          durationMs: 5500,
        });
      }
    }

    const isAliveFocus = (bid: number): boolean => {
      const fb = state.buildings.get(bid);
      return (fb !== undefined && fb.hp > 0) || state.attractors.some((a) => a.id === bid && a.hp > 0);
    };
    if (state.droneOrder) {
      if (state.droneOrder.focusBuildingId !== undefined && !isAliveFocus(state.droneOrder.focusBuildingId)) {
        state.droneOrder.focusBuildingId = undefined;
      }
      if (!hasCombatDrones && (state.reinforceSquad === 0 || !hasActiveFactory)) {
        state.droneOrder = null;
      }
    }
    if (state.baseFocusBuildingId !== null && !isAliveFocus(state.baseFocusBuildingId)) {
      state.baseFocusBuildingId = null;
    }
    if (state.baseMoveTarget !== null) {
      const ownZ = state.zones.get(state.playerId);
      if (!ownZ || Math.hypot(ownZ.x - state.baseMoveTarget.x, ownZ.y - state.baseMoveTarget.y) <= 18) {
        state.baseMoveTarget = null;
      }
    }

    if (!state.hasDroneForces()) {
      state.focus = "base";
      state.droneOrder = null;
      const onDronesCam =
        state.camera.kind === "follow_drones" ||
        (state.camera.kind === "fly_to" && state.camera.next === "follow_drones");
      if (onDronesCam) {
        const ownZ = state.zones.get(state.playerId);
        state.camera = ownZ
          ? { kind: "fly_to", targetX: ownZ.x, targetY: ownZ.y, next: "follow_hq" }
          : { kind: "follow_hq" };
      }
    }
  }

  // Projectiles
  state.projectiles.clear();
  state.projectileMotion.beginSnapshot();
  for (const p of msg.projectiles) {
    state.projectiles.set(p.id, p);
    state.projectileMotion.push(p.id, p.x, p.y, serverDtSec, tickDelta, 1500);
  }
  state.projectileMotion.endSnapshot();

  // Essence orbs + pickup sparkle
  state.essenceMotion.beginSnapshot();
  seenEssenceScratch.clear();
  for (const e of msg.essence) {
    seenEssenceScratch.add(e.id);
    state.essence.set(e.id, e);
    state.essenceMotion.push(e.id, e.x, e.y, serverDtSec, tickDelta, 900);
  }
  state.essenceMotion.endSnapshot();
  for (const [id, oldE] of state.essence) {
    if (!seenEssenceScratch.has(id)) {
      state.essence.delete(id);
      state.effects.push({
        x: oldE.x,
        y: oldE.y,
        radius: 4,
        maxRadius: 15,
        color: "#ffd166",
        alpha: 0.72,
      });
    }
  }

  for (const [bid, until] of state.pendingSoldIds) {
    if (!state.buildings.has(bid) || now >= until) state.pendingSoldIds.delete(bid);
  }
  for (const [slotKey, until] of state.pendingBuildSlots) {
    if (now >= until) state.pendingBuildSlots.delete(slotKey);
  }

  if (state.interaction.kind === "building_card") {
    const selB = state.buildings.get(state.interaction.buildingId);
    if (!selB || selB.hp <= 0) state.interaction = { kind: "command" };
  }
}

export function stepStateEffects(state: ClientGameState, dt: number): void {
  const now = performance.now();
  state.zoneMotion.decayErrors(dt);
  state.unitMotion.decayErrors(dt);
  state.projectileMotion.decayErrors(dt);
  state.essenceMotion.decayErrors(dt);

  for (const [id, hit] of state.buildingHitEffects) {
    if (now >= hit.untilMs) state.buildingHitEffects.delete(id);
  }
  let tfWrite = 0;
  for (let i = 0; i < state.teleportFlashes.length; i++) {
    const f = state.teleportFlashes[i];
    if (now < f.untilMs) state.teleportFlashes[tfWrite++] = f;
  }
  state.teleportFlashes.length = tfWrite;
  for (let i = state.effects.length - 1; i >= 0; i--) {
    const e = state.effects[i];
    e.radius += (e.maxRadius - e.radius) * Math.min(1, dt * (e.speed ?? 10));
    e.alpha -= dt * (e.decay ?? 2.5);
    if (e.alpha <= 0) state.effects.splice(i, 1);
  }
}
