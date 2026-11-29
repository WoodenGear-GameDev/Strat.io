import { beaconExtRadius } from "../hex.ts";
import type { ServerMessage } from "../protocol.ts";
import type { ClientGameState } from "./index.ts";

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
      state.packetLossJitterMs = state.packetLossJitterMs * 0.8 + jitter * 0.2;
      // Adaptive interpolation window: stays crisp on clean LAN, absorbs spikes smoothly on unstable links
      const targetInterval = Math.min(
        260,
        Math.max(baseInterval * 0.9, Math.min(rawInterval, expectedMs) + state.packetLossJitterMs * 0.35),
      );
      state.tickIntervalMs = state.tickIntervalMs * 0.72 + targetInterval * 0.28;
    }
  } else {
    state.tickIntervalMs = Math.max(30, Math.min(260, baseInterval));
  }
  state.lastSnapArrivalMs = now;
  state.snapshotTime = now;
  state.snapExtraSec = 0;
  state.snapElapsedSec = 0;

  // Double-buffer units + feed packet-loss motion compensator
  const nextUnits = state.prevUnits;
  nextUnits.clear();
  state.unitMotion.beginSnapshot();
  for (const u of msg.units) {
    nextUnits.set(u.id, u);
    state.unitMotion.push(u.id, u.x, u.y, serverDtSec, 1250);
    if (u.ownerId === state.playerId) {
      const oldU = state.units.get(u.id);
      if (oldU && u.hp < oldU.hp) {
        state.lastDamagedAtMs = now;
      }
    }
  }
  state.unitMotion.endSnapshot();

  let activeSquadUnitDied = false;
  for (const [id, oldU] of state.units) {
    if (!nextUnits.has(id)) {
      if (oldU.ownerId === state.playerId) {
        state.lastDamagedAtMs = now;
        if (state.activeSquad > 0 && oldU.squad === state.activeSquad) {
          activeSquadUnitDied = true;
        }
      }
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

  // Double-buffer zones + feed packet-loss motion compensator
  const nextZones = state.prevZones;
  nextZones.clear();
  state.zoneMotion.beginSnapshot();
  for (const z of msg.zones) {
    nextZones.set(z.playerId, z);
    state.zoneMotion.push(z.playerId, z.x, z.y, serverDtSec, 1200);
    const oldZ = state.zones.get(z.playerId);
    if (oldZ && Math.hypot(z.x - oldZ.x, z.y - oldZ.y) > 220) {
      state.teleportFlashes.push({ x: oldZ.x, y: oldZ.y, startMs: now, untilMs: now + 6500 });
      state.teleportFlashes.push({ x: z.x, y: z.y, startMs: now, untilMs: now + 6500 });
    }
  }
  state.zoneMotion.endSnapshot();

  // Double-buffer buildings
  const nextBuildings = state.buildingBuf;
  nextBuildings.clear();
  for (const b of msg.buildings) {
    nextBuildings.set(b.id, b);
    const oldB = state.buildings.get(b.id);
    if (oldB && oldB.hp > 0 && b.hp === 0) {
      if (b.ownerId === state.playerId) {
        state.lastDamagedAtMs = now;
        state.lastBaseDamagedAtMs = now;
      }
      state.buildingHitEffects.delete(b.id);
      const z = nextZones.get(b.ownerId) ?? state.zones.get(b.ownerId);
      if (z) {
        if (b.ownerId === state.playerId) {
          state.lastDamagedAtMs = now;
          state.lastBaseDamagedAtMs = now;
        }
        state.effects.push({
          x: z.x + b.relX,
          y: z.y + b.relY,
          radius: 10,
          maxRadius: 50,
          color: "#ffb454",
          alpha: 0.98,
        });
      }
    } else if (oldB && b.hp < oldB.hp) {
      if (b.ownerId === state.playerId) {
        state.lastDamagedAtMs = now;
        state.lastBaseDamagedAtMs = now;
      }
      state.buildingHitEffects.set(b.id, { startMs: now, untilMs: now + 220 });
      const z = nextZones.get(b.ownerId) ?? state.zones.get(b.ownerId);
      if (z) {
        const bx = z.x + b.relX;
        const by = z.y + b.relY;
        for (let k = 0; k < 2; k++) {
          const ang = Math.random() * Math.PI * 2;
          const off = 8 + Math.random() * 14;
          state.effects.push({
            x: bx + Math.cos(ang) * off,
            y: by + Math.sin(ang) * off,
            radius: 3,
            maxRadius: 16,
            color: k === 0 ? "#ffb454" : "#ff6b6b",
            alpha: 0.95,
          });
        }
      }
    } else if (oldB && oldB.repairDs > 0 && b.repairDs === 0 && b.hp > 0) {
      const z = nextZones.get(b.ownerId) ?? state.zones.get(b.ownerId);
      if (z) {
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
  }

  // Precompute current-snapshot vision check (using nextZones & nextUnits, NOT stale previous snapshot)
  // so bases exiting Fog-of-War when our scout dies or moves away NEVER trigger fake HQ explosions.
  const isInsideCurrentVision = (wx: number, wy: number, margin: number): boolean => {
    if (state.playerId === null) return false;
    const ownZ = nextZones.get(state.playerId);
    const baseVisionExtra = state.balance.world.base_vision_extra ?? 360;
    const nodeVisionExtra = state.balance.world.node_vision_extra ?? 220;
    const unitVisionRadius = state.balance.world.unit_vision_radius ?? 290;
    if (ownZ) {
      let turretCount = 0;
      for (const b of nextBuildings.values()) {
        if (b.ownerId !== state.playerId || b.hp <= 0) continue;
        if (b.kind === 2) turretCount++;
        if (b.kind === 5) {
          const extR = beaconExtRadius(b.level, state.balance) + nodeVisionExtra - margin;
          if (extR > 0 && Math.hypot(wx - (ownZ.x + b.relX), wy - (ownZ.y + b.relY)) <= extR) {
            return true;
          }
        }
      }
      const perTurret = state.balance.world.turret_vision_per_turret ?? 20;
      const turretCap = state.balance.world.turret_vision_cap ?? 240;
      const baseR = ownZ.radius + baseVisionExtra + Math.min(turretCap, turretCount * perTurret) - margin;
      if (baseR > 0 && Math.hypot(wx - ownZ.x, wy - ownZ.y) <= baseR) {
        return true;
      }
    }
    const unitR = unitVisionRadius - margin;
    if (unitR > 0) {
      for (const u of nextUnits.values()) {
        if (u.ownerId === state.playerId && Math.hypot(wx - u.x, wy - u.y) <= unitR) {
          return true;
        }
      }
    }
    return false;
  };

  for (const [id, oldB] of state.buildings) {
    if (!nextBuildings.has(id)) {
      state.buildingHitEffects.delete(id);
      if (oldB.hp > 0) {
        const z = state.zones.get(oldB.ownerId);
        if (z) {
          const bx = z.x + oldB.relX;
          const by = z.y + oldB.relY;
          if (oldB.kind === 0) {
            const zoneGone = !nextZones.has(oldB.ownerId);
            const wasTeleporting = state.teleports.some((t) => t.ownerId === oldB.ownerId);
            const isOwnHq = oldB.ownerId === state.playerId;
            // Only explode HQ if genuinely destroyed: must be inside CURRENT vision (with margin) AND damaged
            // (a full-HP HQ vanishing from snapshot is always Fog-of-War exit or teleport, never a 1-tick kill).
            const wasDamaged = oldB.hp < oldB.maxHp;
            const destroyedInView =
              zoneGone &&
              !wasTeleporting &&
              (isOwnHq || (wasDamaged && isInsideCurrentVision(bx, by, 42)));
            if (destroyedInView) {
              const isHiveHq = state.isHivePlayer(oldB.ownerId);
              const mainColor = isOwnHq ? "#a8c7fa" : isHiveHq ? "#4ade80" : "#ff6b6b";
              const accentColor = isOwnHq ? "#ffd166" : isHiveHq ? "#bbf7d0" : "#ffb454";
              const flashFill = isOwnHq
                ? "rgba(168, 199, 250, 0.36)"
                : isHiveHq
                  ? "rgba(74, 222, 128, 0.34)"
                  : "rgba(255, 130, 102, 0.38)";
              const r = Math.max(95, z.radius);
              // Core flash burst
              state.effects.push({
                x: bx,
                y: by,
                radius: 18,
                maxRadius: r * 1.15,
                color: "#fff3c4",
                fill: flashFill,
                lineWidth: 2.6,
                alpha: 0.96,
                speed: 8.5,
                decay: 2.0,
              });
              // Outer base-scale shockwave ring
              state.effects.push({
                x: bx,
                y: by,
                radius: 22,
                maxRadius: r * 1.9,
                color: mainColor,
                lineWidth: 4.2,
                alpha: 1.0,
                speed: 6.0,
                decay: 1.25,
              });
              // Inner accent shockwave
              state.effects.push({
                x: bx,
                y: by,
                radius: 12,
                maxRadius: r * 1.35,
                color: accentColor,
                lineWidth: 3.0,
                alpha: 0.95,
                speed: 7.4,
                decay: 1.55,
              });
              // Radial rim explosion pops
              const pops = 7;
              for (let i = 0; i < pops; i++) {
                const ang = (i / pops) * Math.PI * 2 + (Math.random() - 0.5) * 0.4;
                const dist = r * (0.4 + Math.random() * 0.55);
                state.effects.push({
                  x: bx + Math.cos(ang) * dist,
                  y: by + Math.sin(ang) * dist,
                  radius: 5,
                  maxRadius: 24 + Math.random() * 14,
                  color: i % 2 === 0 ? accentColor : mainColor,
                  lineWidth: 2.2,
                  alpha: 0.92,
                  speed: 8.5,
                  decay: 1.8,
                });
              }
            }
          }
          // Non-HQ buildings trigger their destruction explosion on hp > 0 -> hp === 0 (ruin transition) above;
          // vanishing from snapshot while hp > 0 means Fog-of-War exit or sell, so never spawn a fake explosion.
        }
      }
    }
  }

  // Detect destroyed active Beacons and trigger a layered golden-cyan shockwave explosion
  for (const oldA of state.attractors) {
    if (oldA.hp <= 0) continue;
    const stillAlive = msg.attractors.some((a) => a.id === oldA.id && a.hp > 0);
    if (!stillAlive) {
      const r = oldA.radius;
      // Core flash burst
      state.effects.push({
        x: oldA.x,
        y: oldA.y,
        radius: r * 0.65,
        maxRadius: r * 3.0,
        color: "#fff3c4",
        fill: "rgba(255, 224, 130, 0.42)",
        lineWidth: 2.8,
        alpha: 0.96,
        speed: 8.2,
        decay: 1.95,
        overFog: true,
      });
      // Main golden shockwave ring
      state.effects.push({
        x: oldA.x,
        y: oldA.y,
        radius: r * 0.8,
        maxRadius: r * 5.6,
        color: "#ffd166",
        lineWidth: 4.8,
        alpha: 1.0,
        speed: 5.6,
        decay: 1.12,
        overFog: true,
      });
      // Secondary cyan crystal shockwave
      state.effects.push({
        x: oldA.x,
        y: oldA.y,
        radius: r * 0.4,
        maxRadius: r * 4.0,
        color: "#7cf2d4",
        lineWidth: 3.2,
        alpha: 0.95,
        speed: 6.8,
        decay: 1.4,
        overFog: true,
      });
      // Radial rim spark pops
      const sparks = 10;
      for (let i = 0; i < sparks; i++) {
        const ang = (i / sparks) * Math.PI * 2 + (Math.random() - 0.5) * 0.35;
        const dist = r * (1.0 + Math.random() * 1.4);
        state.effects.push({
          x: oldA.x + Math.cos(ang) * dist,
          y: oldA.y + Math.sin(ang) * dist,
          radius: 6,
          maxRadius: 28 + Math.random() * 14,
          color: i % 3 === 0 ? "#7cf2d4" : i % 2 === 0 ? "#ffd166" : "#ffb454",
          lineWidth: 2.3,
          alpha: 0.94,
          speed: 8.4,
          decay: 1.75,
          overFog: true,
        });
      }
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

  // Swap double-buffered maps
  state.prevZones = state.zones;
  state.zones = nextZones;

  state.buildingBuf = state.buildings;
  state.buildings = nextBuildings;

  state.prevUnits = state.units;
  state.units = nextUnits;

  // Spawn soft green shield-entry ripple when a Hive drone passes through a shielded base barrier
  for (const [uid, u] of nextUnits) {
    if (!state.isHivePlayer(u.ownerId)) continue;
    const prevU = state.prevUnits.get(uid);
    if (!prevU) continue;
    for (const z of nextZones.values()) {
      if ((z.flags & 1) === 0 || z.shieldU8 <= 0 || (z.flags & 16) !== 0) continue;
      const shieldR = z.radius + 18;
      const prevD = Math.hypot(prevU.x - z.x, prevU.y - z.y);
      const curD = Math.hypot(u.x - z.x, u.y - z.y);
      if (prevD > shieldR && curD <= shieldR) {
        const ang = Math.atan2(u.y - z.y, u.x - z.x);
        const rx = z.x + Math.cos(ang) * shieldR;
        const ry = z.y + Math.sin(ang) * shieldR;
        // Layered green shield-breach ripple (~1.2s duration so Hive pass-through is clearly readable)
        state.effects.push({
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
        });
        state.effects.push({
          x: rx,
          y: ry,
          radius: 4,
          maxRadius: 34,
          color: "#bbf7d0",
          lineWidth: 2.4,
          alpha: 0.95,
          speed: 4.2,
          decay: 1.05,
        });
      }
    }
  }

  // Track squad continuity, auto-merges, and death-spot freeze hold
  if (state.playerId !== null) {
    const liveSquads = new Map<number, { sx: number; sy: number; cnt: number }>();
    for (const u of nextUnits.values()) {
      if (u.ownerId !== state.playerId) continue;
      const cur = liveSquads.get(u.squad) ?? { sx: 0, sy: 0, cnt: 0 };
      cur.sx += u.x;
      cur.sy += u.y;
      cur.cnt += 1;
      liveSquads.set(u.squad, cur);
    }
    // Single-squad continuity: keep active order only while combat drones exist (or reinforce is active),
    // and clear stale targets once drones return to patrol.
    const combatInfo = liveSquads.get(1);
    const hasCombatDrones = combatInfo !== undefined && combatInfo.cnt > 0;
    let hasActiveFactory = false;
    let ownEngines = 0;
    let ownGens = 0;
    for (const b of state.buildings.values()) {
      if (b.ownerId !== state.playerId || b.hp <= 0) continue;
      if (b.kind === 3 && (b.meta & 0x01) === 0) {
        hasActiveFactory = true;
      } else if (b.kind === 6) {
        ownEngines++;
      } else if (b.kind === 1) {
        ownGens++;
      }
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
    const droneOrd = state.squadOrders.get(1);
    if (droneOrd) {
      if (droneOrd.focusBuildingId) {
        const fb = state.buildings.get(droneOrd.focusBuildingId);
        const alive =
          (fb !== undefined && fb.hp > 0) ||
          state.attractors.some((a) => a.id === droneOrd.focusBuildingId && a.hp > 0);
        if (!alive) {
          droneOrd.focusBuildingId = undefined;
        }
      }
      if (!hasCombatDrones && (state.reinforceSquad === 0 || !hasActiveFactory)) {
        state.squadOrders.delete(1);
      }
    }
    if (state.baseFocusBuildingId !== null) {
      const fb = state.buildings.get(state.baseFocusBuildingId);
      const alive =
        (fb !== undefined && fb.hp > 0) ||
        state.attractors.some((a) => a.id === state.baseFocusBuildingId && a.hp > 0);
      if (!alive) {
        state.baseFocusBuildingId = null;
      }
    }
    if (state.baseMoveTarget !== null) {
      const ownZ = state.zones.get(state.playerId);
      if (!ownZ || Math.hypot(ownZ.x - state.baseMoveTarget.x, ownZ.y - state.baseMoveTarget.y) <= 18) {
        state.baseMoveTarget = null;
      }
    }

    if (state.camera.kind === "follow_drones") {
      if (hasCombatDrones) {
        if (state.droneFreezeHold && state.droneFreezeHold.squad === 1) {
          let caughtUp = false;
          for (const u of nextUnits.values()) {
            if (u.ownerId !== state.playerId || u.squad !== 1) continue;
            if (Math.hypot(u.x - state.droneFreezeHold.x, u.y - state.droneFreezeHold.y) <= 180) {
              caughtUp = true;
              break;
            }
          }
          if (caughtUp) state.droneFreezeHold = null;
        } else if (activeSquadUnitDied && state.lastSquadCentroid) {
          let minDist = Infinity;
          for (const u of nextUnits.values()) {
            if (u.ownerId !== state.playerId || u.squad !== 1) continue;
            const d = Math.hypot(u.x - state.lastSquadCentroid.x, u.y - state.lastSquadCentroid.y);
            if (d < minDist) minDist = d;
          }
          if (minDist > 160) {
            state.droneFreezeHold = {
              squad: 1,
              x: state.lastSquadCentroid.x,
              y: state.lastSquadCentroid.y,
            };
          }
        }
      } else {
        state.droneFreezeHold = null;
        // Auto-return camera from Drones to Base when squad is wiped AND (AutoReinforce is OFF or no active Barracks exist)
        if (state.reinforceSquad === 0 || !hasActiveFactory) {
          state.camera = { kind: "follow_hq" };
          state.activeSquad = 0;
          if (state.interaction.kind === "command") {
            state.interaction = { kind: "command", touchTarget: "base" };
          }
          state.dronesWereNearBase = true;
        }
      }
    } else if (state.camera.kind === "follow_hq") {
      state.droneFreezeHold = null;
      // Auto-switch camera from Base to Drones ONLY when in follow_hq + command mode and combat drones travel far
      const ownZ = state.zones.get(state.playerId);
      if (hasCombatDrones && combatInfo && ownZ) {
        const cx = combatInfo.sx / combatInfo.cnt;
        const cy = combatInfo.sy / combatInfo.cnt;
        const distFromBase = Math.hypot(cx - ownZ.x, cy - ownZ.y);
        const farThreshold = ownZ.radius + 460;
        if (distFromBase <= ownZ.radius + 260) {
          state.dronesWereNearBase = true;
        } else if (
          distFromBase > farThreshold &&
          state.dronesWereNearBase &&
          state.interaction.kind === "command"
        ) {
          state.dronesWereNearBase = false;
          state.camera = { kind: "follow_drones" };
          state.activeSquad = 1;
        }
      } else {
        state.dronesWereNearBase = true;
      }
    } else {
      state.droneFreezeHold = null;
    }
  }

  // Double-buffer projectiles + feed packet-loss motion compensator
  const nextProjectiles = state.prevProjectiles;
  nextProjectiles.clear();
  state.projectileMotion.beginSnapshot();
  for (const p of msg.projectiles) {
    nextProjectiles.set(p.id, p);
    state.projectileMotion.push(p.id, p.x, p.y, serverDtSec, 1500);
  }
  state.projectileMotion.endSnapshot();
  state.prevProjectiles = state.projectiles;
  state.projectiles = nextProjectiles;

  // Double-buffer dropped Essence orbs with subtle golden absorption sparkle
  const nextEssence = state.prevEssence;
  nextEssence.clear();
  state.essenceMotion.beginSnapshot();
  for (const e of msg.essence) {
    nextEssence.set(e.id, e);
    state.essenceMotion.push(e.id, e.x, e.y, serverDtSec, 900);
  }
  state.essenceMotion.endSnapshot();
  for (const [id, oldE] of state.essence) {
    if (!nextEssence.has(id)) {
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
  state.prevEssence = state.essence;
  state.essence = nextEssence;

  // Clear confirmed pending sold IDs & expired pending build slots
  for (const [bid, until] of state.pendingSoldIds) {
    if (!state.buildings.has(bid) || now >= until) {
      state.pendingSoldIds.delete(bid);
    }
  }
  for (const [slotKey, until] of state.pendingBuildSlots) {
    if (now >= until) {
      state.pendingBuildSlots.delete(slotKey);
    }
  }

  if (state.interaction.kind === "building_card") {
    const selB = state.buildings.get(state.interaction.buildingId);
    if (!selB || selB.hp <= 0) {
      state.interaction = { kind: "command", touchTarget: state.interaction.prevTouchTarget };
    }
  }
}

export function stepStateEffects(state: ClientGameState, dt: number): void {
  const now = performance.now();
  state.zoneMotion.decayErrors(dt);
  state.unitMotion.decayErrors(dt);
  state.projectileMotion.decayErrors(dt);
  state.essenceMotion.decayErrors(dt);

  for (const [id, hit] of state.buildingHitEffects) {
    if (now >= hit.untilMs) {
      state.buildingHitEffects.delete(id);
    }
  }
  let tfWrite = 0;
  for (let i = 0; i < state.teleportFlashes.length; i++) {
    const f = state.teleportFlashes[i];
    if (now < f.untilMs) {
      state.teleportFlashes[tfWrite++] = f;
    }
  }
  state.teleportFlashes.length = tfWrite;
  for (let i = state.effects.length - 1; i >= 0; i--) {
    const e = state.effects[i];
    e.radius += (e.maxRadius - e.radius) * Math.min(1, dt * (e.speed ?? 10));
    e.alpha -= dt * (e.decay ?? 2.5);
    if (e.alpha <= 0) {
      state.effects.splice(i, 1);
    }
  }
}
