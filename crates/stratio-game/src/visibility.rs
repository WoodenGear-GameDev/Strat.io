//! Базовый серверный туман войны (Anti-MapHack, `docs/network_and_meta.md` §3).
//! Скрытые чужие базы, дроны и боевые события физически не сериализуются в `Snapshot`.
//! Для видимых чужих баз вырезаются приватные поля (`teleport.target`, `energy/essence_invested`).
//! Все формулы обзора и глобальных маркеров переиспользуются напрямую из `stratio_core::vision`.

use stratio_core::BalanceConfig;
use stratio_core::arena;
use stratio_core::spatial::{QueryStamp, SpatialGrid};
use stratio_core::vision;
use stratio_core::world::{BaseMotion, PlayerBase, WorldState};
use stratio_protocol::{
    AttractorSnapshot, BaseSnapshot, BuildingSnapshot, CrystalSnapshot, DroneSnapshot, HitscanShot,
    LeaderboardEntry, MeleeHit, RedFogMarker, RepairSnapshot, RewardBurst, RuinSnapshot,
    ShieldSnapshot, TeleportSnapshot, WorldSnapshot,
};
use stratio_types::{DroneKind, DroneRole, TurretMode};

/// Глобальные маркеры и пространственные сетки поверх тумана войны (вычисляются один раз за тик на всю комнату).
pub struct GlobalMarkers {
    pub attractors: Vec<AttractorSnapshot>,
    pub red_fog: Vec<RedFogMarker>,
    pub drone_grid: SpatialGrid<usize>,
    pub crystal_grid: SpatialGrid<usize>,
}

/// Собирает глобальные маркеры (Аттракторы, красный туман) и сетки дронов/кристаллов один раз за тик.
pub fn collect_global_markers(world: &WorldState, balance: &BalanceConfig) -> GlobalMarkers {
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

    let mut drone_grid =
        SpatialGrid::new(balance.world.map_radius, balance.world.spatial_cell_size);
    for (idx, d) in world.drones.items.iter().enumerate() {
        drone_grid.insert(idx, d.x, d.y, 0.0);
    }

    let mut crystal_grid =
        SpatialGrid::new(balance.world.map_radius, balance.world.spatial_cell_size);
    for (idx, c) in world.crystals.items.iter().enumerate() {
        if c.hp > 0.0 {
            crystal_grid.insert(idx, c.x, c.y, c.radius);
        }
    }

    GlobalMarkers {
        attractors,
        red_fog,
        drone_grid,
        crystal_grid,
    }
}

/// Собирает персональный `WorldSnapshot` для игрока `player_id`,
/// вырезая все чужие объекты и боевые события вне его кругов обзора.
pub fn build_player_snapshot(
    player_id: u32,
    last_ack_seq: u32,
    world: &WorldState,
    global: &GlobalMarkers,
    stamp: &mut QueryStamp,
    balance: &BalanceConfig,
) -> Option<WorldSnapshot> {
    let my_base = world.bases.get(&player_id)?;
    let pad = balance.world.server_fog_pad;
    let visible = vision::collect_visible_world(
        player_id,
        world,
        &global.drone_grid,
        &global.crystal_grid,
        stamp,
        balance,
    )?;
    let vision = &visible.vision;

    // 1. Базы: своя всегда видна полностью; чужая — без приватных полей.
    let mut visible_bases = Vec::with_capacity(visible.base_ids.len());
    for &other_id in &visible.base_ids {
        if let Some(base) = world.bases.get(&other_id) {
            visible_bases.push(build_base_snapshot(base, other_id == player_id, balance));
        }
    }

    // 2. Дроны: упаковываем уже отфильтрованные `visible.drone_indices`.
    let mut visible_drones = Vec::with_capacity(visible.drone_indices.len());
    for &idx in &visible.drone_indices {
        let d = &world.drones.items[idx];
        let color_id = world.bases.get(&d.owner_id).map_or(0, |b| b.color_id);
        let role = if d.state.is_squad() {
            DroneRole::Squad
        } else {
            DroneRole::Garrison
        };
        visible_drones.push(DroneSnapshot {
            id: d.id,
            owner_id: d.owner_id,
            color_id,
            kind: d.kind,
            role,
            x: d.x,
            y: d.y,
            hp: d.hp,
            max_hp: d.max_hp,
        });
    }

    // 3. Кристаллы: упаковываем уже отфильтрованные `visible.crystal_indices`.
    let visible_crystals: Vec<CrystalSnapshot> = visible
        .crystal_indices
        .iter()
        .map(|&idx| {
            let c = &world.crystals.items[idx];
            CrystalSnapshot {
                id: c.id,
                x: c.x,
                y: c.y,
                radius: c.radius,
                hp: c.hp,
                max_hp: c.max_hp,
                is_large: c.is_large,
            }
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
            kind: b.kind,
            amount: b.amount,
        })
        .collect();

    // 5. Боевые события (`HitscanShot`, `MeleeHit`) — только если видимы в обзоре.
    let hitscan_shots: Vec<HitscanShot> = world
        .combat
        .last_hitscan_shots
        .iter()
        .filter(|s| {
            vision::is_circle_visible(s.from_x, s.from_y, pad, vision)
                || vision::is_circle_visible(s.to_x, s.to_y, pad.max(s.splash_radius), vision)
        })
        .map(|s| HitscanShot {
            from_x: s.from_x,
            from_y: s.from_y,
            to_x: s.to_x,
            to_y: s.to_y,
            weapon_type: s.weapon_type,
            owner_color: s.owner_color,
            splash_radius: s.splash_radius,
        })
        .collect();

    let melee_hits: Vec<MeleeHit> = world
        .combat
        .last_melee_hits
        .iter()
        .filter(|m| vision::is_circle_visible(m.x, m.y, pad, vision))
        .map(|m| MeleeHit {
            drone_id: m.drone_id,
            dir_u8: m.dir_u8,
        })
        .collect();

    let base_target = match my_base.motion {
        BaseMotion::Order { last_x, last_y, .. } => Some((last_x, last_y)),
        BaseMotion::Idle | BaseMotion::Teleporting { .. } => None,
    };

    Some(WorldSnapshot {
        tick: world.tick,
        last_ack_seq,
        energy: my_base.economy.energy(),
        essence: my_base.economy.essence(),
        score: my_base.score.round() as u32,
        auto_reinforce: my_base.squad.auto_reinforce,
        squad_target: my_base.squad.order.snapshot_xy(),
        base_target,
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
            let turret_mode = b.turret_mode().unwrap_or(TurretMode::Autocannon);
            BuildingSnapshot {
                slot,
                kind: b.kind,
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
                barracks_drone,
                turret_mode,
            }
        })
        .collect();
    let ruins = base
        .grid
        .ruins()
        .iter()
        .map(|(&slot, &remaining_sec)| RuinSnapshot {
            slot,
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
        teleport_aiming: base.teleport_aiming,
        buildings,
        ruins,
    }
}
