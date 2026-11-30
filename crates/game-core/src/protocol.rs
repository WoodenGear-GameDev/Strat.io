use crate::types::PlayerId;

#[derive(Debug, Clone, PartialEq)]
pub enum ClientMessage {
    Join {
        auth_or_name: String,
        skin_id: u16,
        team_id: u8,
    },
    Build {
        building_kind: u8,
        rel_x: f32,
        rel_y: f32,
    },
    UpgradeBuilding {
        building_id: u32,
    },
    SellBuilding {
        building_id: u32,
    },
    ArmyCommand {
        squad: u8,
        mode: u8,
        target_x: f32,
        target_y: f32,
    },
    TeleportZone {
        target_x: f32,
        target_y: f32,
    },
    Ping {
        client_time_ms: u32,
    },
    ConfigureBuilding {
        building_id: u32,
        meta: u8,
    },
    RepairBuilding {
        building_id: u32,
    },
    SetBaseMoveOrFocus {
        target_x: f32,
        target_y: f32,
        focus_building_id: u32,
    },
    SetSquadTarget {
        squad: u8,
        target_x: f32,
        target_y: f32,
        focus_building_id: u32,
    },
}

#[derive(Debug, Clone)]
pub struct SnapshotZone {
    pub player_id: PlayerId,
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    pub team_id: u8,
    pub skin_id: u16,
    pub flags: u8,
    pub shield_u8: u8,
}

#[derive(Debug, Clone)]
pub struct SnapshotBuilding {
    pub id: u32,
    pub owner_id: PlayerId,
    pub kind: u8,
    pub level: u8,
    pub meta: u8,
    pub rel_x: f32,
    pub rel_y: f32,
    pub hp: u16,
    pub max_hp: u16,
    pub angle: u8,
    pub repair_ds: u8,
    pub repair_total_ds: u8,
    pub reconfig_ds: u8,
}

#[derive(Debug, Clone)]
pub struct SnapshotUnit {
    pub id: u32,
    pub owner_id: PlayerId,
    pub kind: u8,
    pub squad: u8,
    pub x: f32,
    pub y: f32,
    pub hp: u16,
    pub max_hp: u16,
}

#[derive(Debug, Clone)]
pub struct SnapshotProjectile {
    pub id: u32,
    pub owner_id: PlayerId,
    pub kind: u8,
    pub x: f32,
    pub y: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct SnapshotTeleport {
    pub owner_id: PlayerId,
    pub target_x: f32,
    pub target_y: f32,
    pub progress_u8: u8,
}

#[derive(Debug, Clone, Copy)]
pub struct SnapshotAttractor {
    pub id: u32,
    pub x: f32,
    pub y: f32,
    pub hp: u32,
    pub max_hp: u32,
    pub radius: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct SnapshotHeat {
    pub x: f32,
    pub y: f32,
    pub intensity_u8: u8,
}

#[derive(Debug, Clone, Copy)]
pub struct SnapshotEssence {
    pub id: u32,
    pub x: f32,
    pub y: f32,
    pub amount: u16,
}

#[derive(Debug, Clone)]
pub struct PlayerMetaEntry {
    pub player_id: PlayerId,
    pub name: String,
    pub team_id: u8,
    pub skin_id: u16,
}

#[derive(Debug, Clone)]
pub struct LeaderboardEntry {
    pub player_id: PlayerId,
    pub score: u32,
}

#[derive(Debug, Clone)]
pub enum ServerMessage {
    Welcome {
        player_id: PlayerId,
        map_radius: f32,
        tick_rate: u8,
    },
    Snapshot {
        tick: u32,
        score: u32,
        r_eq: f32,
        energy: f32,
        trophies: f32,
        unit_count: u16,
        unit_cap: u16,
        teleport_cd_sec: u8,
        zones: Vec<SnapshotZone>,
        buildings: Vec<SnapshotBuilding>,
        units: Vec<SnapshotUnit>,
        projectiles: Vec<SnapshotProjectile>,
        teleports: Vec<SnapshotTeleport>,
        attractors: Vec<SnapshotAttractor>,
        heats: Vec<SnapshotHeat>,
        essence: Vec<SnapshotEssence>,
        ack_cmd_seq: u16,
    },
    PlayerMeta {
        players: Vec<PlayerMetaEntry>,
    },
    MatchLeaderboard {
        entries: Vec<LeaderboardEntry>,
    },
    GameOver {
        score: u32,
        survival_sec: u32,
        kills: u32,
        buildings_destroyed: u32,
        reason: u8,
    },
    ActionError {
        code: u8,
    },
    Pong {
        client_time_ms: u32,
        server_tick: u32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProtocolError {
    EmptyPacket,
    UnknownOpcode(u8),
    UnexpectedEof,
    InvalidUtf8,
}

struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    fn read_bytes(&mut self, len: usize) -> Result<&'a [u8], ProtocolError> {
        if self.pos + len > self.buf.len() {
            return Err(ProtocolError::UnexpectedEof);
        }
        let slice = &self.buf[self.pos..self.pos + len];
        self.pos += len;
        Ok(slice)
    }

    fn read_u8(&mut self) -> Result<u8, ProtocolError> {
        Ok(self.read_bytes(1)?[0])
    }

    fn read_u16(&mut self) -> Result<u16, ProtocolError> {
        let b = self.read_bytes(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }

    fn read_u32(&mut self) -> Result<u32, ProtocolError> {
        let b = self.read_bytes(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn read_f32(&mut self) -> Result<f32, ProtocolError> {
        let b = self.read_bytes(4)?;
        Ok(f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn read_string(&mut self) -> Result<String, ProtocolError> {
        let len = self.read_u16()? as usize;
        let bytes = self.read_bytes(len)?;
        std::str::from_utf8(bytes)
            .map(|s| s.to_owned())
            .map_err(|_| ProtocolError::InvalidUtf8)
    }
}

fn write_string(out: &mut Vec<u8>, s: &str) {
    let bytes = s.as_bytes();
    let len = bytes.len().min(u16::MAX as usize) as u16;
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&bytes[..len as usize]);
}

impl ClientMessage {
    pub fn decode(data: &[u8]) -> Result<Self, ProtocolError> {
        if data.is_empty() {
            return Err(ProtocolError::EmptyPacket);
        }
        let mut r = Reader::new(data);
        let opcode = r.read_u8()?;
        match opcode {
            0x01 => Ok(Self::Join {
                auth_or_name: r.read_string()?,
                skin_id: r.read_u16()?,
                team_id: r.read_u8()?,
            }),
            0x02 => Ok(Self::Build {
                building_kind: r.read_u8()?,
                rel_x: r.read_f32()?,
                rel_y: r.read_f32()?,
            }),
            0x03 => Ok(Self::UpgradeBuilding {
                building_id: r.read_u32()?,
            }),
            0x04 => Ok(Self::SellBuilding {
                building_id: r.read_u32()?,
            }),
            0x05 => Ok(Self::ArmyCommand {
                squad: r.read_u8()?,
                mode: r.read_u8()?,
                target_x: r.read_f32()?,
                target_y: r.read_f32()?,
            }),
            0x07 => Ok(Self::TeleportZone {
                target_x: r.read_f32()?,
                target_y: r.read_f32()?,
            }),
            0x08 => Ok(Self::Ping {
                client_time_ms: r.read_u32()?,
            }),
            0x0A => Ok(Self::ConfigureBuilding {
                building_id: r.read_u32()?,
                meta: r.read_u8()?,
            }),
            0x0B => Ok(Self::RepairBuilding {
                building_id: r.read_u32()?,
            }),
            0x0C => Ok(Self::SetBaseMoveOrFocus {
                target_x: r.read_f32()?,
                target_y: r.read_f32()?,
                focus_building_id: r.read_u32()?,
            }),
            0x0D => Ok(Self::SetSquadTarget {
                squad: r.read_u8()?,
                target_x: r.read_f32()?,
                target_y: r.read_f32()?,
                focus_building_id: r.read_u32()?,
            }),
            other => Err(ProtocolError::UnknownOpcode(other)),
        }
    }
}

pub const SNAPSHOT_HEADER_BYTES: usize = 26;
pub const SNAPSHOT_ZONE_BYTES: usize = 16;
pub const SNAPSHOT_BUILDING_BYTES: usize = 14;
pub const SNAPSHOT_UNIT_BYTES: usize = 12;
pub const SNAPSHOT_PROJECTILE_BYTES: usize = 10;
pub const SNAPSHOT_TELEPORT_BYTES: usize = 7;
pub const SNAPSHOT_ATTRACTOR_BYTES: usize = 14;
pub const SNAPSHOT_HEAT_BYTES: usize = 5;
pub const SNAPSHOT_ESSENCE_BYTES: usize = 9;

const SNAP_POS_SCALE: f32 = 4.0;
const SNAP_REL_SCALE: f32 = 16.0;

#[inline]
fn write_varu32(out: &mut Vec<u8>, mut val: u32) {
    while val >= 0x80 {
        out.push(((val as u8) & 0x7f) | 0x80);
        val >>= 7;
    }
    out.push(val as u8);
}

#[inline]
fn quantize_i16(val: f32, scale: f32) -> i16 {
    (val * scale)
        .round()
        .clamp(f32::from(i16::MIN), f32::from(i16::MAX)) as i16
}

#[inline]
fn quantize_u16(val: f32, scale: f32) -> u16 {
    (val * scale).round().clamp(0.0, f32::from(u16::MAX)) as u16
}

#[allow(clippy::too_many_arguments)]
pub fn write_snapshot_body(
    out: &mut Vec<u8>,
    zones: &[SnapshotZone],
    buildings: &[SnapshotBuilding],
    units: &[SnapshotUnit],
    projectiles: &[SnapshotProjectile],
    teleports: &[SnapshotTeleport],
    attractors: &[SnapshotAttractor],
    heats: &[SnapshotHeat],
    essence: &[SnapshotEssence],
    ack_cmd_seq: u16,
) {
    write_varu32(out, zones.len() as u32);
    for z in zones {
        write_varu32(out, z.player_id);
        out.extend_from_slice(&z.x.to_le_bytes());
        out.extend_from_slice(&z.y.to_le_bytes());
        out.extend_from_slice(&quantize_u16(z.radius, SNAP_POS_SCALE).to_le_bytes());
        out.push(z.team_id);
        write_varu32(out, u32::from(z.skin_id));
        out.push(z.flags);
        if (z.flags & 1) != 0 {
            out.push(z.shield_u8);
        }
    }

    write_varu32(out, buildings.len() as u32);
    for b in buildings {
        write_varu32(out, b.id);
        write_varu32(out, b.owner_id);
        let is_damaged = b.hp < b.max_hp;
        let has_repair = b.repair_ds > 0 || b.repair_total_ds > 0;
        let has_reconfig = b.reconfig_ds > 0;
        let packed = (b.kind & 0x07)
            | ((b.level & 0x03) << 3)
            | (if is_damaged { 0x20 } else { 0 })
            | (if has_repair { 0x40 } else { 0 })
            | (if has_reconfig { 0x80 } else { 0 });
        out.push(packed);
        out.push(b.meta);
        out.extend_from_slice(&quantize_i16(b.rel_x, SNAP_REL_SCALE).to_le_bytes());
        out.extend_from_slice(&quantize_i16(b.rel_y, SNAP_REL_SCALE).to_le_bytes());
        write_varu32(out, u32::from(b.max_hp));
        if is_damaged {
            write_varu32(out, u32::from(b.hp));
        }
        if b.kind == 2 && b.hp > 0 {
            out.push(b.angle);
        }
        if has_repair {
            out.push(b.repair_ds);
            out.push(b.repair_total_ds);
        }
        if has_reconfig {
            out.push(b.reconfig_ds);
        }
    }

    write_varu32(out, units.len() as u32);
    for u in units {
        write_varu32(out, u.id);
        write_varu32(out, u.owner_id);
        let is_damaged = u.hp < u.max_hp;
        let intruder = (u.squad & 0x80) != 0;
        let packed = (u.squad & 0x0f)
            | (if intruder { 0x10 } else { 0 })
            | ((u.kind & 0x03) << 5)
            | (if is_damaged { 0x80 } else { 0 });
        out.push(packed);
        out.extend_from_slice(&quantize_i16(u.x, SNAP_POS_SCALE).to_le_bytes());
        out.extend_from_slice(&quantize_i16(u.y, SNAP_POS_SCALE).to_le_bytes());
        write_varu32(out, u32::from(u.max_hp));
        if is_damaged {
            write_varu32(out, u32::from(u.hp));
        }
    }

    write_varu32(out, projectiles.len() as u32);
    for p in projectiles {
        write_varu32(out, p.id);
        write_varu32(out, p.owner_id);
        out.push(p.kind);
        out.extend_from_slice(&quantize_i16(p.x, SNAP_POS_SCALE).to_le_bytes());
        out.extend_from_slice(&quantize_i16(p.y, SNAP_POS_SCALE).to_le_bytes());
    }

    write_varu32(out, teleports.len() as u32);
    for t in teleports {
        write_varu32(out, t.owner_id);
        out.extend_from_slice(&quantize_i16(t.target_x, SNAP_POS_SCALE).to_le_bytes());
        out.extend_from_slice(&quantize_i16(t.target_y, SNAP_POS_SCALE).to_le_bytes());
        out.push(t.progress_u8);
    }

    write_varu32(out, attractors.len() as u32);
    for a in attractors {
        write_varu32(out, a.id);
        out.extend_from_slice(&quantize_i16(a.x, SNAP_POS_SCALE).to_le_bytes());
        out.extend_from_slice(&quantize_i16(a.y, SNAP_POS_SCALE).to_le_bytes());
        write_varu32(out, a.hp);
        write_varu32(out, a.max_hp);
        out.extend_from_slice(&quantize_u16(a.radius, SNAP_POS_SCALE).to_le_bytes());
    }

    write_varu32(out, heats.len() as u32);
    for h in heats {
        out.extend_from_slice(&quantize_i16(h.x, SNAP_POS_SCALE).to_le_bytes());
        out.extend_from_slice(&quantize_i16(h.y, SNAP_POS_SCALE).to_le_bytes());
        out.push(h.intensity_u8);
    }

    write_varu32(out, essence.len() as u32);
    for e in essence {
        write_varu32(out, e.id);
        out.extend_from_slice(&quantize_i16(e.x, SNAP_POS_SCALE).to_le_bytes());
        out.extend_from_slice(&quantize_i16(e.y, SNAP_POS_SCALE).to_le_bytes());
        write_varu32(out, u32::from(e.amount));
    }

    out.extend_from_slice(&ack_cmd_seq.to_le_bytes());
}

#[allow(clippy::too_many_arguments)]
pub fn write_snapshot_header(
    out: &mut Vec<u8>,
    tick: u32,
    score: u32,
    r_eq: f32,
    energy: f32,
    trophies: f32,
    unit_count: u16,
    unit_cap: u16,
    teleport_cd_sec: u8,
) {
    out.push(0x82);
    out.extend_from_slice(&tick.to_le_bytes());
    out.extend_from_slice(&score.to_le_bytes());
    out.extend_from_slice(&r_eq.to_le_bytes());
    out.extend_from_slice(&energy.to_le_bytes());
    out.extend_from_slice(&trophies.to_le_bytes());
    out.extend_from_slice(&unit_count.to_le_bytes());
    out.extend_from_slice(&unit_cap.to_le_bytes());
    out.push(teleport_cd_sec);
}

impl ServerMessage {
    pub fn encode(&self) -> Vec<u8> {
        let cap = match self {
            Self::Welcome { .. } => 10,
            Self::Snapshot {
                zones,
                buildings,
                units,
                projectiles,
                teleports,
                attractors,
                heats,
                essence,
                ..
            } => {
                SNAPSHOT_HEADER_BYTES
                    + 2
                    + zones.len() * SNAPSHOT_ZONE_BYTES
                    + 2
                    + buildings.len() * SNAPSHOT_BUILDING_BYTES
                    + 2
                    + units.len() * SNAPSHOT_UNIT_BYTES
                    + 2
                    + projectiles.len() * SNAPSHOT_PROJECTILE_BYTES
                    + 2
                    + teleports.len() * SNAPSHOT_TELEPORT_BYTES
                    + 2
                    + attractors.len() * SNAPSHOT_ATTRACTOR_BYTES
                    + 2
                    + heats.len() * SNAPSHOT_HEAT_BYTES
                    + 2
                    + essence.len() * SNAPSHOT_ESSENCE_BYTES
            }
            Self::PlayerMeta { players } => {
                3 + players
                    .iter()
                    .map(|p| 9 + p.name.len().min(u16::MAX as usize))
                    .sum::<usize>()
            }
            Self::MatchLeaderboard { entries } => 2 + entries.len().min(u8::MAX as usize) * 8,
            Self::GameOver { .. } => 18,
            Self::ActionError { .. } => 2,
            Self::Pong { .. } => 9,
        };
        let mut out = Vec::with_capacity(cap);
        match self {
            Self::Welcome {
                player_id,
                map_radius,
                tick_rate,
            } => {
                out.push(0x81);
                out.extend_from_slice(&player_id.to_le_bytes());
                out.extend_from_slice(&map_radius.to_le_bytes());
                out.push(*tick_rate);
            }
            Self::Snapshot {
                tick,
                score,
                r_eq,
                energy,
                trophies,
                unit_count,
                unit_cap,
                teleport_cd_sec,
                zones,
                buildings,
                units,
                projectiles,
                teleports,
                attractors,
                heats,
                essence,
                ack_cmd_seq,
            } => {
                write_snapshot_header(
                    &mut out,
                    *tick,
                    *score,
                    *r_eq,
                    *energy,
                    *trophies,
                    *unit_count,
                    *unit_cap,
                    *teleport_cd_sec,
                );
                write_snapshot_body(
                    &mut out,
                    zones,
                    buildings,
                    units,
                    projectiles,
                    teleports,
                    attractors,
                    heats,
                    essence,
                    *ack_cmd_seq,
                );
            }
            Self::PlayerMeta { players } => {
                out.push(0x83);
                out.extend_from_slice(&(players.len() as u16).to_le_bytes());
                for p in players {
                    out.extend_from_slice(&p.player_id.to_le_bytes());
                    write_string(&mut out, &p.name);
                    out.push(p.team_id);
                    out.extend_from_slice(&p.skin_id.to_le_bytes());
                }
            }
            Self::MatchLeaderboard { entries } => {
                out.push(0x84);
                let count = entries.len().min(u8::MAX as usize) as u8;
                out.push(count);
                for e in entries.iter().take(count as usize) {
                    out.extend_from_slice(&e.player_id.to_le_bytes());
                    out.extend_from_slice(&e.score.to_le_bytes());
                }
            }
            Self::GameOver {
                score,
                survival_sec,
                kills,
                buildings_destroyed,
                reason,
            } => {
                out.push(0x85);
                out.extend_from_slice(&score.to_le_bytes());
                out.extend_from_slice(&survival_sec.to_le_bytes());
                out.extend_from_slice(&kills.to_le_bytes());
                out.extend_from_slice(&buildings_destroyed.to_le_bytes());
                out.push(*reason);
            }
            Self::ActionError { code } => {
                out.push(0x86);
                out.push(*code);
            }
            Self::Pong {
                client_time_ms,
                server_tick,
            } => {
                out.push(0x87);
                out.extend_from_slice(&client_time_ms.to_le_bytes());
                out.extend_from_slice(&server_tick.to_le_bytes());
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compact_snapshot_packs_smaller_than_legacy_and_encodes_conditionally() {
        let msg = ServerMessage::Snapshot {
            tick: 120,
            score: 500,
            r_eq: 1200.0,
            energy: 250.5,
            trophies: 40.0,
            unit_count: 2,
            unit_cap: 10,
            teleport_cd_sec: 0,
            zones: vec![SnapshotZone {
                player_id: 1,
                x: 100.0,
                y: -200.0,
                radius: 95.0,
                team_id: 0,
                skin_id: 2,
                flags: 1,
                shield_u8: 200,
            }],
            buildings: vec![
                SnapshotBuilding {
                    id: 10,
                    owner_id: 1,
                    kind: 1,
                    level: 2,
                    meta: 0,
                    rel_x: 34.0,
                    rel_y: -18.5,
                    hp: 400,
                    max_hp: 400,
                    angle: 0,
                    repair_ds: 0,
                    repair_total_ds: 0,
                    reconfig_ds: 0,
                },
                SnapshotBuilding {
                    id: 11,
                    owner_id: 1,
                    kind: 2,
                    level: 3,
                    meta: 1,
                    rel_x: -50.0,
                    rel_y: 25.0,
                    hp: 300,
                    max_hp: 600,
                    angle: 128,
                    repair_ds: 15,
                    repair_total_ds: 30,
                    reconfig_ds: 12,
                },
            ],
            units: vec![SnapshotUnit {
                id: 100,
                owner_id: 1,
                kind: 0,
                squad: 1,
                x: 312.25,
                y: -410.5,
                hp: 145,
                max_hp: 145,
            }],
            projectiles: vec![SnapshotProjectile {
                id: 200,
                owner_id: 1,
                kind: 0,
                x: 330.0,
                y: -400.0,
            }],
            teleports: vec![],
            attractors: vec![],
            heats: vec![],
            essence: vec![SnapshotEssence {
                id: 300,
                x: 55.5,
                y: 77.25,
                amount: 12,
            }],
            ack_cmd_seq: 7,
        };
        let bytes = msg.encode();
        assert_eq!(bytes[0], 0x82);
        assert!(bytes.len() < 120, "unexpectedly large compact snapshot: {}", bytes.len());
    }
}
