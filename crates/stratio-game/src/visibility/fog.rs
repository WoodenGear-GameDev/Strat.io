//! Базовый серверный туман войны (Anti-MapHack, `docs/network_and_meta.md` §3).
//! Скрытые чужие базы, дроны и боевые события физически не сериализуются в `Snapshot`.
//! Для видимых чужих баз вырезаются приватные поля (`teleport.target`, `energy/essence_invested`).
//! Все формулы обзора и глобальных маркеров переиспользуются напрямую из `stratio_core::vision`.

use stratio_core::BalanceConfig;
use stratio_core::arena;
use stratio_core::grid::{AxialCoord, Rhombus};
use stratio_core::types::{BuildingKind, DroneKind, SlotId, TurretMode};
use stratio_core::vision;
use stratio_core::world::{BaseMotion, PlayerBase, WorldState};
use stratio_protocol::{
    AttractorSnapshot, BaseSnapshot, BuildingSnapshot, DroneSnapshot, HitscanShot, IntruderPing,
    LeaderboardEntry, MeleeHit, NetBuildingKind, NetDroneKind, NetDroneRole, NetSlot,
    NetTurretMode, NetWeaponType, RedFogMarker, RepairSnapshot, RuinSnapshot, ShieldSnapshot,
    TeleportSnapshot, TopLeaderMarker, WorldSnapshot,
};

/// Глобальные маркеры поверх тумана войны (вычисляются один раз за тик на всю комнату).
pub struct GlobalMarkers {
    pub top_leaders: Vec<TopLeaderMarker>,
    pub intruder_pings: Vec<IntruderPing>,
    pub red_fog: Vec<RedFogMarker>,
}

/// Декодирует сетевой слот `NetSlot` в внутренний `SlotId` ядра.
pub fn decode_slot(slot: NetSlot) -> Option<SlotId> {
    match slot {
        NetSlot::Full { q, r } => Some(SlotId::Full(AxialCoord { q, r })),
        NetSlot::Rhombus { q, r, sector } => {
            Rhombus::from_index(sector).map(|rh| SlotId::Rhombus(AxialCoord { q, r }, rh))
        }
    }
}

/// Типобезопасное преобразование сетевого вида модуля в доменный `BuildingKind`.
pub fn decode_building_kind(kind: NetBuildingKind) -> BuildingKind {
    match kind {
        NetBuildingKind::Hq => BuildingKind::Hq,
        NetBuildingKind::Generator => BuildingKind::Generator,
        NetBuildingKind::Turret => BuildingKind::Turret,
        NetBuildingKind::Barracks => BuildingKind::Barracks,
        NetBuildingKind::Node => BuildingKind::Node,
        NetBuildingKind::Engine => BuildingKind::Engine,
    }
}

/// Типобезопасное преобразование сетевого типа дрона в доменный `DroneKind`.
pub fn decode_drone_kind(kind: NetDroneKind) -> DroneKind {
    match kind {
        NetDroneKind::Raider => DroneKind::Raider,
        NetDroneKind::Shooter => DroneKind::Shooter,
        NetDroneKind::Titan => DroneKind::Titan,
    }
}

/// Типобезопасное преобразование сетевого режима Турели в доменный `TurretMode`.
pub fn decode_turret_mode(mode: NetTurretMode) -> TurretMode {
    match mode {
        NetTurretMode::Autocannon => TurretMode::Autocannon,
        NetTurretMode::Plasma => TurretMode::Plasma,
        NetTurretMode::Siege => TurretMode::Siege,
    }
}

/// Собирает глобальные маркеры (Топ-3, `intruder_ping`, красный туман) один раз за тик.
pub fn collect_global_markers(world: &WorldState, balance: &BalanceConfig) -> GlobalMarkers {
    let top_leaders = vision::collect_top_leaders(world, balance)
        .into_iter()
        .map(|p| TopLeaderMarker {
            x: p.x,
            y: p.y,
            color_id: p.color_id,
            rank: p.rank,
        })
        .collect();
    let intruder_pings = vision::collect_intruder_pings(world, balance)
        .into_iter()
        .map(|p| IntruderPing {
            x: p.x,
            y: p.y,
            color_id: p.color_id,
        })
        .collect();
    let red_fog = world
        .combat
        .red_fog
        .iter()
        .map(|spot| RedFogMarker {
            x: spot.x,
            y: spot.y,
        })
        .collect();
    GlobalMarkers {
        top_leaders,
        intruder_pings,
        red_fog,
    }
}

/// Собирает персональный `WorldSnapshot` для игрока `player_id`,
/// вырезая все чужие объекты и боевые события вне его кругов обзора.
pub fn build_player_snapshot(
    player_id: u32,
    last_ack_seq: u32,
    world: &WorldState,
    global: &GlobalMarkers,
    balance: &BalanceConfig,
) -> Option<WorldSnapshot> {
    let my_base = world.bases.get(&player_id)?;
    let pad = balance.world.server_fog_pad;

    let vision = vision::collect_player_vision(
        player_id,
        my_base.x,
        my_base.y,
        &my_base.grid,
        &world.drones.items,
        balance,
    );

    // 1. Базы: своя всегда видна полностью; чужая — по кругу Вельцля, но без приватных полей.
    let mut visible_bases = Vec::new();
    for (&other_id, base) in &world.bases {
        let is_own = other_id == player_id;
        let welzl = base.grid.welzl();
        let visible = is_own
            || vision::is_circle_visible(
                base.x + welzl.x,
                base.y + welzl.y,
                welzl.radius + pad,
                &vision,
            );
        if visible {
            visible_bases.push(build_base_snapshot(base, is_own, balance));
        }
    }

    // 2. Дроны: свои всегда видны; чужие — только внутри кругов обзора.
    let mut visible_drones = Vec::new();
    for d in &world.drones.items {
        let visible = d.owner_id == player_id || vision::is_circle_visible(d.x, d.y, pad, &vision);
        if !visible {
            continue;
        }
        let color_id = world.bases.get(&d.owner_id).map_or(0, |b| b.color_id);
        let role = if d.state.is_squad() {
            NetDroneRole::Squad
        } else {
            NetDroneRole::Garrison
        };
        visible_drones.push(DroneSnapshot {
            id: d.id,
            owner_id: d.owner_id,
            color_id,
            kind: encode_drone_kind(d.kind),
            role,
            x: d.x,
            y: d.y,
            hp: d.hp,
            max_hp: d.max_hp,
        });
    }

    // 3. Боевые события (`HitscanShot`, `MeleeHit`) — только если видимы в обзоре.
    let hitscan_shots: Vec<HitscanShot> = world
        .combat
        .last_hitscan_shots
        .iter()
        .filter(|s| {
            vision::is_circle_visible(s.from_x, s.from_y, pad, &vision)
                || vision::is_circle_visible(s.to_x, s.to_y, pad, &vision)
        })
        .map(|s| HitscanShot {
            from_x: s.from_x,
            from_y: s.from_y,
            to_x: s.to_x,
            to_y: s.to_y,
            weapon_type: encode_weapon_type(s.weapon_type),
            owner_color: s.owner_color,
        })
        .collect();

    let melee_hits: Vec<MeleeHit> = world
        .combat
        .last_melee_hits
        .iter()
        .filter(|m| vision::is_circle_visible(m.x, m.y, pad, &vision))
        .map(|m| MeleeHit {
            drone_id: m.drone_id,
            dir_u8: m.dir_u8,
        })
        .collect();

    let attractors: Vec<AttractorSnapshot> = world
        .attractors
        .items
        .iter()
        .map(|a| AttractorSnapshot {
            id: a.id,
            ring: a.ring,
            x: a.x,
            y: a.y,
            radius: a.radius,
            hp: a.hp,
            max_hp: a.max_hp,
            telegraph_remaining_sec: a.telegraph_remaining_sec,
        })
        .collect();

    Some(WorldSnapshot {
        tick: world.tick,
        last_ack_seq,
        energy: my_base.economy.energy(),
        essence: my_base.economy.essence(),
        score: my_base.score.round() as u32,
        auto_reinforce: my_base.squad.auto_reinforce,
        squad_target: my_base.squad.order.snapshot_xy(),
        under_attack: my_base.combat.last_attacked_sec < 1.0,
        bases: visible_bases,
        drones: visible_drones,
        attractors,
        hitscan_shots,
        melee_hits,
        top_leaders: global.top_leaders.clone(),
        intruder_pings: global.intruder_pings.clone(),
        red_fog: global.red_fog.clone(),
    })
}

/// Собирает таблицу лидеров текущего матча (`~1` Гц, топ-10 по `score`).
pub fn build_match_leaderboard(world: &WorldState) -> Vec<LeaderboardEntry> {
    let mut list: Vec<&PlayerBase> = world.bases.values().filter(|b| !b.is_hive()).collect();
    list.sort_by(|a, b| b.score.total_cmp(&a.score));
    list.into_iter()
        .take(10)
        .map(|b| LeaderboardEntry {
            nickname: b.nickname.clone(),
            color_id: b.color_id,
            score: b.score.round() as u32,
            kills: b.kills,
        })
        .collect()
}

fn build_base_snapshot(base: &PlayerBase, is_own: bool, balance: &BalanceConfig) -> BaseSnapshot {
    let welzl = base.grid.welzl();
    let buildings = base
        .grid
        .buildings()
        .iter()
        .map(|(&slot, b)| {
            let (barracks_paused, barracks_drone) =
                b.barracks_info().unwrap_or((false, DroneKind::Raider));
            let turret_mode = encode_turret_mode(b.turret_mode().unwrap_or(TurretMode::Autocannon));
            BuildingSnapshot {
                slot: encode_slot(slot),
                kind: encode_building_kind(b.kind),
                level: b.level,
                hp: b.hp,
                max_hp: b.max_hp,
                // Чужие вложения ресурсов не раскрываются клиенту (Anti-MapHack).
                energy_invested: if is_own { b.energy_invested } else { 0.0 },
                essence_invested: if is_own { b.essence_invested } else { 0.0 },
                repair: b.repair.map(|r| RepairSnapshot {
                    remaining_hp: r.remaining_hp,
                    hp_per_sec: r.hp_per_sec,
                }),
                barracks_paused,
                barracks_drone: encode_drone_kind(barracks_drone),
                turret_mode,
            }
        })
        .collect();
    let ruins = base
        .grid
        .ruins()
        .iter()
        .map(|(&slot, &remaining_sec)| RuinSnapshot {
            slot: encode_slot(slot),
            remaining_sec,
        })
        .collect();

    let shield = base
        .combat
        .shield
        .snapshot_info()
        .map(|(remaining_sec, is_upgrade)| ShieldSnapshot {
            remaining_sec,
            is_upgrade,
        });
    let teleport = match base.motion {
        BaseMotion::Teleporting {
            target_x,
            target_y,
            remaining_sec,
        } => Some(TeleportSnapshot {
            // Враг видит сам факт зарядки телепорта, но не конечную точку прилёта.
            target: if is_own {
                Some((target_x, target_y))
            } else {
                None
            },
            remaining_sec,
        }),
        BaseMotion::Idle | BaseMotion::MoveTo { .. } => None,
    };

    BaseSnapshot {
        player_id: base.id,
        nickname: base.nickname.clone(),
        color_id: base.color_id,
        x: base.x,
        y: base.y,
        welzl_x: welzl.x,
        welzl_y: welzl.y,
        welzl_radius: welzl.radius,
        zone_radius: arena::zone_radius(base.grid.hq_level(), balance),
        shield,
        teleport,
        buildings,
        ruins,
    }
}

fn encode_slot(slot: SlotId) -> NetSlot {
    match slot {
        SlotId::Full(c) => NetSlot::Full { q: c.q, r: c.r },
        SlotId::Rhombus(c, r) => NetSlot::Rhombus {
            q: c.q,
            r: c.r,
            sector: r as u8,
        },
    }
}

fn encode_building_kind(kind: BuildingKind) -> NetBuildingKind {
    match kind {
        BuildingKind::Hq => NetBuildingKind::Hq,
        BuildingKind::Generator => NetBuildingKind::Generator,
        BuildingKind::Turret => NetBuildingKind::Turret,
        BuildingKind::Barracks => NetBuildingKind::Barracks,
        BuildingKind::Node => NetBuildingKind::Node,
        BuildingKind::Engine => NetBuildingKind::Engine,
    }
}

fn encode_drone_kind(kind: DroneKind) -> NetDroneKind {
    match kind {
        DroneKind::Raider => NetDroneKind::Raider,
        DroneKind::Shooter => NetDroneKind::Shooter,
        DroneKind::Titan => NetDroneKind::Titan,
    }
}

fn encode_turret_mode(mode: TurretMode) -> NetTurretMode {
    match mode {
        TurretMode::Autocannon => NetTurretMode::Autocannon,
        TurretMode::Plasma => NetTurretMode::Plasma,
        TurretMode::Siege => NetTurretMode::Siege,
    }
}

fn encode_weapon_type(weapon_type: u8) -> NetWeaponType {
    match weapon_type {
        0 => NetWeaponType::Autocannon,
        1 => NetWeaponType::Plasma,
        2 => NetWeaponType::Siege,
        _ => NetWeaponType::Shooter,
    }
}
