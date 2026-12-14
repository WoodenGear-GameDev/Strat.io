//! Базовый серверный туман войны (Anti-MapHack, `docs/network_and_meta.md` §3).
//! Скрытые чужие базы, дроны и боевые события физически не сериализуются в `Snapshot`.
//! Поверх тумана передаются только Топ-3 лидеров, `intruder_ping` и пятна красного тумана.

use stratio_core::BalanceConfig;
use stratio_core::building::{BuildingKind, SlotId};
use stratio_core::combat;
use stratio_core::drone::{self, DroneKind, SquadOrder, SquadTarget};
use stratio_core::grid::{AxialCoord, Rhombus};
use stratio_core::movement::{self, BaseMotion, VisionArea};
use stratio_core::world::{PlayerBase, WorldState};
use stratio_protocol::{
    AttractorSnapshot, BaseSnapshot, BuildingSnapshot, DroneSnapshot, HitscanShot, IntruderPing,
    LeaderboardEntry, MeleeHit, NetBuildingKind, NetDroneKind, NetDroneRole, NetSlot, RedFogMarker,
    RepairSnapshot, RuinSnapshot, ShieldSnapshot, TeleportSnapshot, TopLeaderMarker, WorldSnapshot,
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

/// Собирает глобальные маркеры (Топ-3, `intruder_ping`, красный туман) один раз за тик.
pub fn collect_global_markers(world: &WorldState, balance: &BalanceConfig) -> GlobalMarkers {
    let top_leaders = collect_top_leaders(world, balance);
    let intruder_pings = collect_intruder_pings(world, balance);
    let red_fog = world
        .combat.red_fog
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

/// Деградирует `SquadTarget::Entity` в `SquadTarget::Point(last_x, last_y)`, если целевой враг
/// исчез или ушёл из всех кругов обзора игрока (скрылся в тумане войны, `docs/client_and_controls.md` §4).
pub fn degrade_hidden_squad_targets(world: &mut WorldState, balance: &BalanceConfig) {
    let pad = balance.world.server_fog_pad;
    let hex_size = balance.world.hex_size;
    let mut updates: Vec<(u32, SquadOrder)> = Vec::new();

    for (&player_id, base) in &world.bases {
        let SquadOrder::Active {
            target:
                SquadTarget::Entity {
                    target_player_id,
                    slot,
                    last_x,
                    last_y,
                },
            had_drones,
        } = base.squad.order
        else {
            continue;
        };

        let Some(target_base) = world.bases.get(&target_player_id) else {
            updates.push((
                player_id,
                SquadOrder::Active {
                    target: SquadTarget::Point {
                        x: last_x,
                        y: last_y,
                    },
                    had_drones,
                },
            ));
            continue;
        };
        if !target_base.grid.has_building(slot) {
            updates.push((
                player_id,
                SquadOrder::Active {
                    target: SquadTarget::Point {
                        x: last_x,
                        y: last_y,
                    },
                    had_drones,
                },
            ));
            continue;
        }

        let vision = movement::collect_player_vision(
            player_id,
            base.x,
            base.y,
            &base.grid,
            &world.drones.items,
            balance,
        );
        let (tx, ty) = combat::building_world_pos(target_base, slot, hex_size);
        let new_target = if is_circle_visible(tx, ty, pad, &vision) {
            SquadTarget::Entity {
                target_player_id,
                slot,
                last_x: tx,
                last_y: ty,
            }
        } else {
            SquadTarget::Point {
                x: last_x,
                y: last_y,
            }
        };
        updates.push((
            player_id,
            SquadOrder::Active {
                target: new_target,
                had_drones,
            },
        ));
    }

    for (player_id, new_order) in updates {
        if let Some(base) = world.bases.get_mut(&player_id) {
            base.squad.order = new_order;
        }
    }
}

/// Собирает персональный `WorldSnapshot` для игрока `player_id`,
/// вырезая все чужие объекты и боевые события вне его кругов обзора.
pub fn build_player_snapshot(
    player_id: u32,
    world: &WorldState,
    global: &GlobalMarkers,
    balance: &BalanceConfig,
) -> Option<WorldSnapshot> {
    let my_base = world.bases.get(&player_id)?;
    let pad = balance.world.server_fog_pad;

    let vision = movement::collect_player_vision(
        player_id,
        my_base.x,
        my_base.y,
        &my_base.grid,
        &world.drones.items,
        balance,
    );

    // 1. Базы: своя всегда видна; чужая — только если её кэшированный круг Вельцля пересекает обзор.
    let mut visible_bases = Vec::new();
    for (&other_id, base) in &world.bases {
        let welzl = base.grid.welzl();
        let visible = other_id == player_id
            || is_circle_visible(base.x + welzl.x, base.y + welzl.y, welzl.radius + pad, &vision);
        if visible {
            visible_bases.push(build_base_snapshot(base, balance));
        }
    }

    // 2. Дроны: свои всегда видны; чужие — только внутри кругов обзора.
    let mut visible_drones = Vec::new();
    for d in &world.drones.items {
        let visible = d.owner_id == player_id || is_circle_visible(d.x, d.y, pad, &vision);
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
        .combat.last_hitscan_shots
        .iter()
        .filter(|s| {
            is_circle_visible(s.from_x, s.from_y, pad, &vision)
                || is_circle_visible(s.to_x, s.to_y, pad, &vision)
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
        .combat.last_melee_hits
        .iter()
        .filter(|m| is_circle_visible(m.x, m.y, pad, &vision))
        .map(|m| MeleeHit {
            drone_id: m.drone_id,
            dir_u8: m.dir_u8,
        })
        .collect();

    let attractors: Vec<AttractorSnapshot> = world
        .attractors.items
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
        last_ack_seq: my_base.last_ack_seq,
        energy: my_base.economy.energy,
        essence: my_base.economy.essence,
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

fn collect_top_leaders(world: &WorldState, balance: &BalanceConfig) -> Vec<TopLeaderMarker> {
    let min_score = balance.world.minimap_leader_min_score;
    let mut ranked: Vec<&PlayerBase> = world
        .bases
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
    for d in &world.drones.items {
        let Some(owner) = world.bases.get(&d.owner_id) else {
            continue;
        };
        if owner.combat.shield.is_ring_pressure_immune() {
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

fn build_base_snapshot(base: &PlayerBase, balance: &BalanceConfig) -> BaseSnapshot {
    let welzl = base.grid.welzl();
    let buildings = base
        .grid
        .buildings()
        .iter()
        .map(|(&slot, b)| {
            let (barracks_paused, barracks_drone) =
                b.barracks_info().unwrap_or((false, DroneKind::Raider));
            let turret_mode = b.turret_mode().map_or(0, |m| m.to_u8());
            BuildingSnapshot {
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
            target_x,
            target_y,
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
        zone_radius: movement::zone_radius(base.grid.hq_level(), balance),
        shield,
        teleport,
        buildings,
        ruins,
    }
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
    NetBuildingKind::from_u8(kind.to_u8()).unwrap_or(NetBuildingKind::Hq)
}

fn encode_drone_kind(kind: DroneKind) -> NetDroneKind {
    NetDroneKind::from_u8(kind.to_u8()).unwrap_or(NetDroneKind::Raider)
}
