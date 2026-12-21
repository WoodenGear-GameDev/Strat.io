//! Базовый серверный туман войны (Anti-MapHack, `docs/network_and_meta.md` §3).
//! Скрытые чужие базы, дроны и боевые события физически не сериализуются в `Snapshot`.
//! Для видимых чужих баз вырезаются приватные поля (`teleport.target`, `energy/essence_invested`).
//! Все формулы обзора и глобальных маркеров переиспользуются напрямую из `stratio_core::vision`.

use stratio_core::BalanceConfig;
use stratio_core::arena;
use stratio_core::grid::{AxialCoord, Rhombus};
use stratio_core::types::{
    BuildingKind, DroneKind, OrderTarget, SlotId, StaticTargetRef, TargetSlot, TurretMode,
    WeaponType,
};
use stratio_core::vision;
use stratio_core::world::{BaseMotion, PlayerBase, RewardKind, WorldState};
use stratio_protocol::{
    AttractorSnapshot, BaseSnapshot, BuildingSnapshot, CrystalSnapshot, DroneSnapshot, HitscanShot,
    LeaderboardEntry, MeleeHit, NetBuildingKind, NetDroneKind, NetDroneRole, NetRewardKind,
    NetSlot, NetTurretMode, NetWeaponType, RedFogMarker, RepairSnapshot, RewardBurst, RuinSnapshot,
    ShieldSnapshot, TeleportSnapshot, WorldSnapshot,
};

/// Глобальные маркеры поверх тумана войны (вычисляются один раз за тик на всю комнату).
pub struct GlobalMarkers {
    pub attractors: Vec<AttractorSnapshot>,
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
    BuildingKind::from_u8(kind as u8).unwrap_or(BuildingKind::Hq)
}

/// Типобезопасное преобразование сетевого типа дрона в доменный `DroneKind`.
pub fn decode_drone_kind(kind: NetDroneKind) -> DroneKind {
    DroneKind::from_u8(kind as u8).unwrap_or(DroneKind::Raider)
}

/// Типобезопасное преобразование сетевого режима Турели в доменный `TurretMode`.
pub fn decode_turret_mode(mode: NetTurretMode) -> TurretMode {
    TurretMode::from_u8(mode as u8).unwrap_or(TurretMode::Autocannon)
}

/// Собирает глобальные маркеры (Аттракторы и красный туман) один раз за тик.
pub fn collect_global_markers(world: &WorldState) -> GlobalMarkers {
    let attractors = world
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
    let red_fog = world
        .combat
        .red_fog
        .iter()
        .map(|spot| RedFogMarker {
            x: spot.x,
            y: spot.y,
        })
        .collect();
    GlobalMarkers { attractors, red_fog }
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

    // 3. Кристаллы: только внутри кругов обзора (туман войны).
    let visible_crystals: Vec<CrystalSnapshot> = world
        .crystals
        .items
        .iter()
        .filter(|c| c.hp > 0.0 && vision::is_circle_visible(c.x, c.y, c.radius + pad, &vision))
        .map(|c| CrystalSnapshot {
            id: c.id,
            x: c.x,
            y: c.y,
            radius: c.radius,
            hp: c.hp,
            max_hp: c.max_hp,
            is_large: c.is_large,
        })
        .collect();

    // 4. Одноразовые события полёта частиц наград (только для самого игрока).
    let reward_bursts: Vec<RewardBurst> = world
        .combat
        .last_reward_bursts
        .iter()
        .filter(|b| b.player_id == player_id)
        .map(|b| RewardBurst {
            x: b.x,
            y: b.y,
            kind: match b.kind {
                RewardKind::Energy => NetRewardKind::Energy,
                RewardKind::Essence => NetRewardKind::Essence,
            },
            amount: b.amount,
        })
        .collect();

    // 5. Боевые события (`HitscanShot`, `MeleeHit`) — только если видимы в обзоре.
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
        attractors: global.attractors.clone(),
        crystals: visible_crystals,
        hitscan_shots,
        melee_hits,
        reward_bursts,
        red_fog: global.red_fog.clone(),
    })
}

/// Собирает таблицу лидеров текущего матча (`~1` Гц, топ-10 по `score`).
pub fn build_match_leaderboard(world: &WorldState) -> Vec<LeaderboardEntry> {
    let mut list: Vec<&PlayerBase> = world.bases.values().collect();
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
            let barracks_drone = b.barracks_drone().unwrap_or(DroneKind::Raider);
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
        BaseMotion::Idle | BaseMotion::Order { .. } => None,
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
    NetBuildingKind::from_u8(kind.to_u8()).unwrap_or(NetBuildingKind::Hq)
}

fn encode_drone_kind(kind: DroneKind) -> NetDroneKind {
    NetDroneKind::from_u8(kind.to_u8()).unwrap_or(NetDroneKind::Raider)
}

fn encode_turret_mode(mode: TurretMode) -> NetTurretMode {
    NetTurretMode::from_u8(mode.to_u8()).unwrap_or(NetTurretMode::Autocannon)
}

fn encode_weapon_type(weapon_type: WeaponType) -> NetWeaponType {
    match weapon_type {
        WeaponType::Autocannon => NetWeaponType::Autocannon,
        WeaponType::Plasma => NetWeaponType::Plasma,
        WeaponType::Siege => NetWeaponType::Siege,
        WeaponType::Shooter => NetWeaponType::Shooter,
    }
}

pub(crate) fn decode_order_target(target: stratio_protocol::NetOrderTarget) -> Option<OrderTarget> {
    match target {
        stratio_protocol::NetOrderTarget::Point { x, y } => Some(OrderTarget::Point { x, y }),
        stratio_protocol::NetOrderTarget::Focus(stratio_protocol::NetStaticTargetRef::Building {
            target_player_id,
            slot,
        }) => decode_slot(slot).map(|slot| {
            OrderTarget::Focus(StaticTargetRef::Building(TargetSlot {
                owner_id: target_player_id,
                slot,
            }))
        }),
        stratio_protocol::NetOrderTarget::Focus(stratio_protocol::NetStaticTargetRef::Attractor(id)) => {
            Some(OrderTarget::Focus(StaticTargetRef::Attractor(id)))
        }
        stratio_protocol::NetOrderTarget::Focus(stratio_protocol::NetStaticTargetRef::Crystal(id)) => {
            Some(OrderTarget::Focus(StaticTargetRef::Crystal(id)))
        }
    }
}
