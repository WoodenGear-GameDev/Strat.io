const textEncoder = new TextEncoder();
const textDecoder = new TextDecoder();

export interface SnapshotZone {
  playerId: number;
  x: number;
  y: number;
  radius: number;
  teamId: number;
  skinId: number;
  flags: number;
  shieldU8: number;
}

export interface SnapshotBuilding {
  id: number;
  ownerId: number;
  kind: number;
  level: number;
  meta: number;
  relX: number;
  relY: number;
  hp: number;
  maxHp: number;
  angle: number;
  repairDs: number;
  repairTotalDs: number;
  reconfigDs: number;
}

export interface SnapshotUnit {
  id: number;
  ownerId: number;
  kind: number;
  squad: number;
  x: number;
  y: number;
  hp: number;
  maxHp: number;
}

export interface SnapshotProjectile {
  id: number;
  ownerId: number;
  kind: number;
  x: number;
  y: number;
}

export interface SnapshotTeleport {
  ownerId: number;
  targetX: number;
  targetY: number;
  progressU8: number;
}

export interface SnapshotAttractor {
  id: number;
  x: number;
  y: number;
  hp: number;
  maxHp: number;
  radius: number;
}

export interface SnapshotHeat {
  x: number;
  y: number;
  intensityU8: number;
}

export interface SnapshotEssence {
  id: number;
  x: number;
  y: number;
  amount: number;
}

export interface PlayerMetaEntry {
  playerId: number;
  name: string;
  teamId: number;
  skinId: number;
}

export interface LeaderboardEntry {
  playerId: number;
  score: number;
}

export type ServerMessage =
  | { type: "Welcome"; playerId: number; mapRadius: number; tickRate: number }
  | {
      type: "Snapshot";
      tick: number;
      score: number;
      rEq: number;
      energy: number;
      trophies: number;
      unitCount: number;
      unitCap: number;
      teleportCdSec: number;
      zones: SnapshotZone[];
      buildings: SnapshotBuilding[];
      units: SnapshotUnit[];
      projectiles: SnapshotProjectile[];
      teleports: SnapshotTeleport[];
      attractors: SnapshotAttractor[];
      heats: SnapshotHeat[];
      essence: SnapshotEssence[];
      ackCmdSeq: number;
    }
  | { type: "PlayerMeta"; players: PlayerMetaEntry[] }
  | { type: "MatchLeaderboard"; entries: LeaderboardEntry[] }
  | {
      type: "GameOver";
      score: number;
      survivalSec: number;
      kills: number;
      buildingsDestroyed: number;
      reason: number;
    }
  | { type: "ActionError"; code: number }
  | { type: "Pong"; clientTimeMs: number; serverTick: number };

export function encodeJoin(authOrName: string, skinId = 0, teamId = 0): Uint8Array {
  const nameBytes = textEncoder.encode(authOrName);
  const buf = new ArrayBuffer(1 + 2 + nameBytes.length + 2 + 1);
  const view = new DataView(buf);
  let offset = 0;

  view.setUint8(offset++, 0x01);
  view.setUint16(offset, nameBytes.length, true);
  offset += 2;
  new Uint8Array(buf, offset, nameBytes.length).set(nameBytes);
  offset += nameBytes.length;
  view.setUint16(offset, skinId, true);
  offset += 2;
  view.setUint8(offset, teamId);

  return new Uint8Array(buf);
}

export function encodeBuild(buildingKind: number, relX: number, relY: number): Uint8Array {
  const buf = new ArrayBuffer(10);
  const view = new DataView(buf);
  view.setUint8(0, 0x02);
  view.setUint8(1, buildingKind);
  view.setFloat32(2, relX, true);
  view.setFloat32(6, relY, true);
  return new Uint8Array(buf);
}

export function encodeUpgradeBuilding(buildingId: number): Uint8Array {
  const buf = new ArrayBuffer(5);
  const view = new DataView(buf);
  view.setUint8(0, 0x03);
  view.setUint32(1, buildingId >>> 0, true);
  return new Uint8Array(buf);
}

export function encodeSellBuilding(buildingId: number): Uint8Array {
  const buf = new ArrayBuffer(5);
  const view = new DataView(buf);
  view.setUint8(0, 0x04);
  view.setUint32(1, buildingId >>> 0, true);
  return new Uint8Array(buf);
}

export function encodeArmyCommand(
  squad: number,
  mode: number,
  targetX: number,
  targetY: number,
): Uint8Array {
  const buf = new ArrayBuffer(11);
  const view = new DataView(buf);
  view.setUint8(0, 0x05);
  view.setUint8(1, squad & 0xff);
  view.setUint8(2, mode);
  view.setFloat32(3, targetX, true);
  view.setFloat32(7, targetY, true);
  return new Uint8Array(buf);
}

export function encodeTeleportZone(targetX: number, targetY: number): Uint8Array {
  const buf = new ArrayBuffer(9);
  const view = new DataView(buf);
  view.setUint8(0, 0x07);
  view.setFloat32(1, targetX, true);
  view.setFloat32(5, targetY, true);
  return new Uint8Array(buf);
}

export function encodePing(clientTimeMs: number): Uint8Array {
  const buf = new ArrayBuffer(5);
  const view = new DataView(buf);
  view.setUint8(0, 0x08);
  view.setUint32(1, clientTimeMs >>> 0, true);
  return new Uint8Array(buf);
}

export function encodeConfigureBuilding(buildingId: number, meta: number): Uint8Array {
  const buf = new ArrayBuffer(6);
  const view = new DataView(buf);
  view.setUint8(0, 0x0a);
  view.setUint32(1, buildingId >>> 0, true);
  view.setUint8(5, meta);
  return new Uint8Array(buf);
}

export function encodeRepairBuilding(buildingId: number): Uint8Array {
  const buf = new ArrayBuffer(5);
  const view = new DataView(buf);
  view.setUint8(0, 0x0b);
  view.setUint32(1, buildingId >>> 0, true);
  return new Uint8Array(buf);
}

export function encodeSetBaseMoveOrFocus(
  targetX: number,
  targetY: number,
  focusBuildingId = 0,
): Uint8Array {
  const buf = new ArrayBuffer(13);
  const view = new DataView(buf);
  view.setUint8(0, 0x0c);
  view.setFloat32(1, targetX, true);
  view.setFloat32(5, targetY, true);
  view.setUint32(9, focusBuildingId >>> 0, true);
  return new Uint8Array(buf);
}

export function encodeSetSquadTarget(
  squad: number,
  targetX: number,
  targetY: number,
  focusBuildingId = 0,
): Uint8Array {
  const buf = new ArrayBuffer(14);
  const view = new DataView(buf);
  view.setUint8(0, 0x0d);
  view.setUint8(1, squad & 0xff);
  view.setFloat32(2, targetX, true);
  view.setFloat32(6, targetY, true);
  view.setUint32(10, focusBuildingId >>> 0, true);
  return new Uint8Array(buf);
}

export function decodeServerMessage(data: Uint8Array): ServerMessage | null {
  if (data.length === 0) return null;
  const view = new DataView(data.buffer, data.byteOffset, data.byteLength);
  let pos = 0;

  const readU8 = (): number => view.getUint8(pos++);
  const readU16 = (): number => {
    const v = view.getUint16(pos, true);
    pos += 2;
    return v;
  };
  const readI16 = (): number => {
    const v = view.getInt16(pos, true);
    pos += 2;
    return v;
  };
  const readU32 = (): number => {
    const v = view.getUint32(pos, true);
    pos += 4;
    return v;
  };
  const readF32 = (): number => {
    const v = view.getFloat32(pos, true);
    pos += 4;
    return v;
  };
  const readVarU32 = (): number => {
    let val = 0;
    let shift = 0;
    while (pos < data.length) {
      const b = data[pos++];
      val |= (b & 0x7f) << shift;
      if ((b & 0x80) === 0) return val >>> 0;
      shift += 7;
    }
    return val >>> 0;
  };
  const readString = (): string => {
    const len = readU16();
    const slice = data.subarray(pos, pos + len);
    pos += len;
    return textDecoder.decode(slice);
  };

  const opcode = readU8();
  switch (opcode) {
    case 0x81:
      return {
        type: "Welcome",
        playerId: readU32(),
        mapRadius: readF32(),
        tickRate: readU8(),
      };
    case 0x82: {
      const tick = readU32();
      const score = readU32();
      const rEq = readF32();
      const energy = readF32();
      const trophies = readF32();
      const unitCount = readU16();
      const unitCap = readU16();
      const teleportCdSec = readU8();

      const zoneCount = readVarU32();
      const zones: SnapshotZone[] = [];
      for (let i = 0; i < zoneCount; i++) {
        const playerId = readVarU32();
        const x = readF32();
        const y = readF32();
        const radius = readU16() * 0.25;
        const teamId = readU8();
        const skinId = readVarU32();
        const flags = readU8();
        const shieldU8 = (flags & 1) !== 0 ? readU8() : 0;
        zones.push({
          playerId,
          x,
          y,
          radius,
          teamId,
          skinId,
          flags,
          shieldU8,
        });
      }

      const buildingCount = readVarU32();
      const buildings: SnapshotBuilding[] = [];
      for (let i = 0; i < buildingCount; i++) {
        const id = readVarU32();
        const ownerId = readVarU32();
        const packed = readU8();
        const kind = packed & 0x07;
        const level = (packed >> 3) & 0x03;
        const isDamaged = (packed & 0x20) !== 0;
        const hasRepair = (packed & 0x40) !== 0;
        const hasReconfig = (packed & 0x80) !== 0;
        const meta = readU8();
        const relX = readI16() * 0.0625;
        const relY = readI16() * 0.0625;
        const maxHp = readVarU32();
        const hp = isDamaged ? readVarU32() : maxHp;
        const angle = kind === 2 && hp > 0 ? readU8() : 0;
        const repairDs = hasRepair ? readU8() : 0;
        const repairTotalDs = hasRepair ? readU8() : 0;
        const reconfigDs = hasReconfig ? readU8() : 0;
        buildings.push({
          id,
          ownerId,
          kind,
          level,
          meta,
          relX,
          relY,
          hp,
          maxHp,
          angle,
          repairDs,
          repairTotalDs,
          reconfigDs,
        });
      }

      const unitLen = readVarU32();
      const units: SnapshotUnit[] = [];
      for (let i = 0; i < unitLen; i++) {
        const id = readVarU32();
        const ownerId = readVarU32();
        const packed = readU8();
        const intruder = (packed & 0x10) !== 0;
        const squad = (packed & 0x0f) | (intruder ? 0x80 : 0);
        const kind = (packed >> 5) & 0x03;
        const isDamaged = (packed & 0x80) !== 0;
        const x = readI16() * 0.25;
        const y = readI16() * 0.25;
        const maxHp = readVarU32();
        const hp = isDamaged ? readVarU32() : maxHp;
        units.push({
          id,
          ownerId,
          kind,
          squad,
          x,
          y,
          hp,
          maxHp,
        });
      }

      const projLen = readVarU32();
      const projectiles: SnapshotProjectile[] = [];
      for (let i = 0; i < projLen; i++) {
        projectiles.push({
          id: readVarU32(),
          ownerId: readVarU32(),
          kind: readU8(),
          x: readI16() * 0.25,
          y: readI16() * 0.25,
        });
      }

      const teleports: SnapshotTeleport[] = [];
      if (pos < data.length) {
        const tpLen = readVarU32();
        for (let i = 0; i < tpLen; i++) {
          teleports.push({
            ownerId: readVarU32(),
            targetX: readI16() * 0.25,
            targetY: readI16() * 0.25,
            progressU8: readU8(),
          });
        }
      }

      const attractors: SnapshotAttractor[] = [];
      if (pos < data.length) {
        const attrLen = readVarU32();
        for (let i = 0; i < attrLen; i++) {
          attractors.push({
            id: readVarU32(),
            x: readI16() * 0.25,
            y: readI16() * 0.25,
            hp: readVarU32(),
            maxHp: readVarU32(),
            radius: readU16() * 0.25,
          });
        }
      }

      const heats: SnapshotHeat[] = [];
      if (pos < data.length) {
        const heatLen = readVarU32();
        for (let i = 0; i < heatLen; i++) {
          heats.push({
            x: readI16() * 0.25,
            y: readI16() * 0.25,
            intensityU8: readU8(),
          });
        }
      }

      const essence: SnapshotEssence[] = [];
      if (pos < data.length) {
        const essenceLen = readVarU32();
        for (let i = 0; i < essenceLen; i++) {
          essence.push({
            id: readVarU32(),
            x: readI16() * 0.25,
            y: readI16() * 0.25,
            amount: readVarU32(),
          });
        }
      }

      let ackCmdSeq = 0;
      if (pos + 2 <= data.length) {
        ackCmdSeq = readU16();
      }

      return {
        type: "Snapshot",
        tick,
        score,
        rEq,
        energy,
        trophies,
        unitCount,
        unitCap,
        teleportCdSec,
        zones,
        buildings,
        units,
        projectiles,
        teleports,
        attractors,
        heats,
        essence,
        ackCmdSeq,
      };
    }
    case 0x83: {
      const count = readU16();
      const players: PlayerMetaEntry[] = [];
      for (let i = 0; i < count; i++) {
        players.push({
          playerId: readU32(),
          name: readString(),
          teamId: readU8(),
          skinId: readU16(),
        });
      }
      return { type: "PlayerMeta", players };
    }
    case 0x84: {
      const count = readU8();
      const entries: LeaderboardEntry[] = [];
      for (let i = 0; i < count; i++) {
        entries.push({
          playerId: readU32(),
          score: readU32(),
        });
      }
      return { type: "MatchLeaderboard", entries };
    }
    case 0x85:
      return {
        type: "GameOver",
        score: readU32(),
        survivalSec: readU32(),
        kills: readU32(),
        buildingsDestroyed: readU32(),
        reason: readU8(),
      };
    case 0x86:
      return {
        type: "ActionError",
        code: readU8(),
      };
    case 0x87:
      return {
        type: "Pong",
        clientTimeMs: readU32(),
        serverTick: readU32(),
      };
    default:
      return null;
  }
}
