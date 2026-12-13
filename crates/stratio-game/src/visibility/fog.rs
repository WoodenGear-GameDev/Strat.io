//! Базовый серверный туман войны (Anti-MapHack, `docs/network_and_meta.md` §3).
//! Скрытые чужие базы, дроны и боевые события физически не сериализуются в `Snapshot`.
//! Поверх тумана передаются только Топ-3 лидеров, `intruder_ping` и пятна красного тумана.

use stratio_core::BalanceConfig;
use stratio_core::building::{BuildingKind, SlotId};
use stratio_core::combat;
use stratio_core::drone::{self, DroneKind, DroneRole, SquadTarget};
use stratio_core::grid;
use stratio_core::movement::{self, VisionArea};
use stratio_core::world::{PlayerBase, WorldState};
use stratio_protocol::{
    AttractorSnapshot, BaseSnapshot, BuildingSnapshot, DroneSnapshot, HitscanShot, IntruderPing,
    LeaderboardEntry, MeleeHit, NetBuildingKind, NetDroneKind, NetDroneRole, NetSlot, RedFogMarker,
    RepairSnapshot, RuinSnapshot, TopLeaderMarker, WorldSnapshot,
};

/// Деградирует `SquadTarget::Entity` в `SquadTarget::Point(last_x, last_y)`, если целевой враг
/// ушёл из всех кругов обзора игрока (скрылся в тумане войны, `docs/client_and_controls.md` §4).
pub fn degrade_hidden_squad_targets(world: &mut WorldState, balance: &BalanceConfig) {
    let pad = balance.world.server_fog_pad;
    let hex_size = balance.world.hex_size;
    let mut updates: Vec<(u32, SquadTarget)> = Vec::new();

    for (&player_id, base) in world.bases() {
        let SquadTarget::Entity {
            target_player_id,
            slot,
            last_x,
            last_y,
        } = base.squad_target
        else {
            continue;
        };

        let Some(target_base) = world.bases().get(&target_player_id) else {
            updates.push((
                player_id,
                SquadTarget::Point {
                    x: last_x,
                    y: last_y,
                },
            ));
            continue;
        };

        let vision = movement::collect_player_vision(
            player_id,
            base.x,
            base.y,
            &base.grid,
            world.drones(),
            balance,
        );
        let (tx, ty) = combat::building_world_pos(target_base, slot, hex_size);
        if is_point_visible(tx, ty, pad, &vision) {
            updates.push((
                player_id,
                SquadTarget::Entity {
                    target_player_id,
                    slot,
                    last_x: tx,
                    last_y: ty,
                },
            ));
        } else {
            updates.push((
                player_id,
                SquadTarget::Point {
                    x: last_x,
                    y: last_y,
                },
            ));
        }
    }

    for (player_id, new_target) in updates {
        if let Some(base) = world.base_mut(player_id) {
            base.squad_target = new_target;
        }
    }
}

/// Собирает персональный `WorldSnapshot` для игрока `player_id`,
/// вырезая все чужие объекты и боевые события вне его кругов обзора.
pub fn build_player_snapshot(
    player_id: u32,
    world: &WorldState,
    balance: &BalanceConfig,
) -> Option<WorldSnapshot> {
    let my_base = world.bases().get(&player_id)?;
    let hex_size = balance.world.hex_size;
    let pad = balance.world.server_fog_pad;

    let vision = movement::collect_player_vision(
        player_id,
        my_base.x,
        my_base.y,
        &my_base.grid,
        world.drones(),
        balance,
    );

    // 1. Базы: своя всегда видна; чужая — только если её окружность Вельцля пересекает обзор.
    let mut visible_bases = Vec::new();
    for (&other_id, base) in world.bases() {
        let welzl = grid::open_hexes_enclosing_circle(base.grid.open_hexes(), hex_size);
        let visible = other_id == player_id
            || is_circle_visible(base.x + welzl.x, base.y + welzl.y, welzl.radius + pad, &vision);
        if visible {
            visible_bases.push(build_base_snapshot(
                base,
                welzl.x,
                welzl.y,
                welzl.radius,
                balance,
            ));
        }
    }

    // 2. Дроны: свои всегда видны; чужие — только внутри кругов обзора.
    let mut visible_drones = Vec::new();
    for d in world.drones() {
        let visible = d.owner_id == player_id || is_point_visible(d.x, d.y, pad, &vision);
        if !visible {
            continue;
        }
        let color_id = world.bases().get(&d.owner_id).map_or(0, |b| b.color_id);
        visible_drones.push(DroneSnapshot {
            id: d.id,
            owner_id: d.owner_id,
            color_id,
            kind: encode_drone_kind(d.kind),
            role: encode_drone_role(d.role),
            x: d.x,
            y: d.y,
            hp: d.hp,
            max_hp: d.max_hp,
        });
    }

    // 3. Боевые события (`HitscanShot`, `MeleeHit`) — только если видимы в обзоре.
    let hitscan_shots: Vec<HitscanShot> = world
        .last_hitscan_shots()
        .iter()
        .filter(|s| {
            is_point_visible(s.from_x, s.from_y, pad, &vision)
                || is_point_visible(s.to_x, s.to_y, pad, &vision)
        })
        .map(|s| HitscanShot {
            from_x: s.from_x,
            from_y: s.from_y,
            to_x: s.to_x,
            to_y: s.to_y,
            weapon_type: s.weapon_type,
            owner_color: s.owner_color,
        })
        .collect();

    let melee_hits: Vec<MeleeHit> = world
        .last_melee_hits()
        .iter()
        .filter(|m| is_point_visible(m.x, m.y, pad, &vision))
        .map(|m| MeleeHit {
            drone_id: m.drone_id,
            dir_u8: m.dir_u8,
        })
        .collect();

    // 4. Глобальные исключения поверх тумана: Топ-3, `intruder_ping` и красный туман.
    let top_leaders = collect_top_leaders(world, balance);
    let intruder_pings = collect_intruder_pings(world, balance);
    let red_fog: Vec<RedFogMarker> = world
        .red_fog()
        .iter()
        .map(|spot| RedFogMarker {
            x: spot.x,
            y: spot.y,
        })
        .collect();

    let attractors: Vec<AttractorSnapshot> = world
        .attractors()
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

    let squad_target = match my_base.squad_target {
        SquadTarget::None => None,
        SquadTarget::Point { x, y } => Some((x, y)),
        SquadTarget::Entity { last_x, last_y, .. } => Some((last_x, last_y)),
    };

    Some(WorldSnapshot {
        tick: world.tick(),
        last_ack_seq: my_base.last_ack_seq,
        energy: my_base.economy.energy,
        essence: my_base.economy.essence,
        score: my_base.score.round() as u32,
        auto_reinforce: my_base.auto_reinforce,
        squad_target,
        under_attack: my_base.last_attacked_sec < 1.0,
        bases: visible_bases,
        drones: visible_drones,
        attractors,
        hitscan_shots,
        melee_hits,
        top_leaders,
        intruder_pings,
        red_fog,
    })
}

/// Собирает таблицу лидеров текущего матча (`~1` Гц, топ-10 по `score`).
pub fn build_match_leaderboard(world: &WorldState) -> Vec<LeaderboardEntry> {
    let mut list: Vec<&PlayerBase> = world.bases().values().filter(|b| !b.is_hive()).collect();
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

fn collect_top_leaders(world: &WorldState, balance: &BalanceConfig) -> Vec<TopLeaderMarker> {
    let min_score = balance.world.minimap_leader_min_score;
    let mut ranked: Vec<&PlayerBase> = world
        .bases()
        .values()
        .filter(|b| !b.is_hive() && b.score >= min_score)
        .collect();
    ranked.sort_by(|a, b| b.score.total_cmp(&a.score));
    ranked
        .into_iter()
        .take(3)
        .enumerate()
        .map(|(i, b)| TopLeaderMarker {
            x: b.x,
            y: b.y,
            color_id: b.color_id,
            rank: (i + 1) as u8,
        })
        .collect()
}

fn collect_intruder_pings(world: &WorldState, balance: &BalanceConfig) -> Vec<IntruderPing> {
    let mut pings = Vec::new();
    for d in world.drones() {
        let Some(owner) = world.bases().get(&d.owner_id) else {
            continue;
        };
        if owner.hq_upgrade_shield {
            continue;
        }
        let ring = drone::ring_of_point(d.x, d.y, balance);
        if owner.grid.hq_level() > ring {
            pings.push(IntruderPing {
                x: d.x,
                y: d.y,
                color_id: owner.color_id,
            });
        }
    }
    pings
}

fn build_base_snapshot(
    base: &PlayerBase,
    welzl_x: f32,
    welzl_y: f32,
    welzl_radius: f32,
    balance: &BalanceConfig,
) -> BaseSnapshot {
    let buildings = base
        .grid
        .buildings()
        .iter()
        .map(|(&slot, b)| BuildingSnapshot {
            slot: encode_slot(slot),
            kind: encode_kind(b.kind),
            level: b.level,
            hp: b.hp,
            max_hp: b.max_hp,
            energy_invested: b.energy_invested,
            essence_invested: b.essence_invested,
            repair: b.repair.map(|r| RepairSnapshot {
                remaining_hp: r.remaining_hp,
                hp_per_sec: r.hp_per_sec,
            }),
            barracks_paused: b.barracks_paused,
            barracks_drone: encode_drone_kind(b.barracks_drone),
            turret_mode: b.turret_mode,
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

    let (teleport_target, teleport_remaining_sec) = match base.teleport {
        Some(tp) => (Some((tp.target_x, tp.target_y)), tp.remaining_sec),
        None => (None, 0.0),
    };

    BaseSnapshot {
        player_id: base.id,
        nickname: base.nickname.clone(),
        color_id: base.color_id,
        x: base.x,
        y: base.y,
        welzl_x,
        welzl_y,
        welzl_radius,
        zone_radius: movement::zone_radius(base.grid.hq_level(), balance),
        has_shield: base.has_shield(),
        teleport_target,
        teleport_remaining_sec,
        buildings,
        ruins,
    }
}

fn is_point_visible(x: f32, y: f32, pad: f32, vision: &[VisionArea]) -> bool {
    vision
        .iter()
        .any(|v| (x - v.x).hypot(y - v.y) <= v.radius + pad)
}

fn is_circle_visible(x: f32, y: f32, r: f32, vision: &[VisionArea]) -> bool {
    vision
        .iter()
        .any(|v| (x - v.x).hypot(y - v.y) <= v.radius + r)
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

fn encode_kind(kind: BuildingKind) -> NetBuildingKind {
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

fn encode_drone_role(role: DroneRole) -> NetDroneRole {
    match role {
        DroneRole::Garrison => NetDroneRole::Garrison,
        DroneRole::Squad => NetDroneRole::Squad,
    }
}
