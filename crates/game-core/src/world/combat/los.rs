use std::collections::HashMap;

use crate::spatial::SpatialGrid;
use crate::types::{EntityId, PlayerId, PlayerState};

/// Physical line-of-sight raycast along segment `(x0, y0) -> (x1, y1)` against live enemy buildings.
/// Friendly buildings (`b_owner == shooter_owner`) NEVER block fire.
/// Returns the FIRST enemy building hit along the ray: `(bid, bi, bx, by, br, bkind)`.
#[allow(clippy::too_many_arguments)]
pub(in super::super) fn raycast_first_enemy_building(
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    shooter_owner: PlayerId,
    extra_pad: f32,
    b_grid: &SpatialGrid,
    building_snap: &[Option<(EntityId, PlayerId, f32, f32, f32, u32, u8)>],
    players: &HashMap<PlayerId, PlayerState>,
) -> Option<(EntityId, usize, f32, f32, f32, u8)> {
    let dx = x1 - x0;
    let dy = y1 - y0;
    let len2 = dx * dx + dy * dy;
    if len2 <= 1e-6 {
        return None;
    }
    let len = len2.sqrt();
    let dir_x = dx / len;
    let dir_y = dy / len;
    let mid_x = (x0 + x1) * 0.5;
    let mid_y = (y0 + y1) * 0.5;
    let query_r = len * 0.5 + 42.0 + extra_pad;

    let mut best_t = f32::INFINITY;
    let mut best: Option<(EntityId, usize, f32, f32, f32, u8)> = None;

    let shooter_is_hive = players.get(&shooter_owner).is_some_and(|p| p.is_hive);

    b_grid.for_each_in_radius(mid_x, mid_y, query_r, |bi, bx, by, _d2| {
        let Some((bid, b_owner, _, _, br, bhp, bkind)) = building_snap[bi] else {
            return;
        };
        if b_owner == shooter_owner || bhp == 0 {
            return;
        }
        // Non-Hive shooters cannot hit shielded buildings; Hives pierce shields so defender buildings
        // MUST still physically block Hive LoS (never let Hive shoot inner connecting generators through outer ones!).
        if !shooter_is_hive
            && b_owner != 0
            && players
                .get(&b_owner)
                .is_some_and(|p| p.spawn_protection_left > 0.0)
        {
            return;
        }

        let r = br + extra_pad;
        let rx = bx - x0;
        let ry = by - y0;
        let proj = rx * dir_x + ry * dir_y;
        // Quick reject behind start or past segment end
        if proj < -r || proj > len + r {
            return;
        }
        let clamped_proj = proj.clamp(0.0, len);
        let px = x0 + dir_x * clamped_proj;
        let py = y0 + dir_y * clamped_proj;
        let perp2 = (bx - px) * (bx - px) + (by - py) * (by - py);
        if perp2 > r * r {
            return;
        }
        let half_chord = (r * r - perp2).max(0.0).sqrt();
        let t_enter = (proj - half_chord).max(0.0);
        if t_enter <= len && t_enter < best_t {
            best_t = t_enter;
            best = Some((bid, bi, bx, by, br, bkind));
        }
    });

    best
}

/// Finds the next live building of `victim_owner` along the line from `(from_rx, from_ry)`
/// toward the victim's HQ `(0, 0)`, falling back to the HQ itself.
pub(in super::super) fn find_next_focus_toward_hq(
    buildings: &[crate::types::Building],
    victim_owner: PlayerId,
    destroyed_id: EntityId,
    from_rx: f32,
    from_ry: f32,
) -> EntityId {
    let from_d = from_rx.hypot(from_ry);
    let mut hq_id: EntityId = 0;
    let mut best_id: EntityId = 0;
    let mut best_score = f32::INFINITY;

    let (dir_x, dir_y) = if from_d > 1.0 {
        (-from_rx / from_d, -from_ry / from_d)
    } else {
        (0.0, 0.0)
    };

    for b in buildings {
        if b.owner_id != victim_owner || b.hp == 0 || b.id == destroyed_id {
            continue;
        }
        if b.kind == 0 {
            hq_id = b.id;
            continue;
        }
        let bd = b.rel_x.hypot(b.rel_y);
        if bd >= from_d - 2.0 {
            continue;
        }
        // Prefer modules strictly closer to HQ and close to the line from destroyed_id -> HQ
        let vx = b.rel_x - from_rx;
        let vy = b.rel_y - from_ry;
        let proj = vx * dir_x + vy * dir_y;
        if proj <= 0.0 {
            continue;
        }
        let perp = (vx - dir_x * proj).hypot(vy - dir_y * proj);
        if perp <= 46.0 {
            let score = proj + perp * 0.5;
            if score < best_score {
                best_score = score;
                best_id = b.id;
            }
        }
    }

    if best_id != 0 {
        best_id
    } else {
        hq_id
    }
}

#[cfg(test)]
mod tests {
    use crate::config::BalanceConfig;
    use crate::protocol::ClientMessage;
    use crate::telemetry::SRC_UNKNOWN;
    use crate::types::{Building, Unit};
    use crate::world::hex::{hex_to_rel, HEX_EDGE_DIRS};
    use crate::world::World;

    #[test]
    fn physical_los_shields_enemy_hq_from_turrets_archers_and_raiders() {
        let raw = include_str!("../../../../../config/balance.json");
        let mut cfg = BalanceConfig::from_json(raw).expect("valid balance.json");
        cfg.world.bot_count = 0;
        cfg.pve.hive_count = 0;
        cfg.pve.attractor_max_active = 0;

        let mut world = World::new(cfg, 42);
        let p1 = world.add_player("Attacker".into(), None, 0, 0);
        let p2 = world.add_player("Defender".into(), None, 0, 0);

        // Place bases within turret/archer/raider strike range and disable spawn protection
        if let Some(z1) = world.zones.get_mut(&p1) {
            z1.x = 0.0;
            z1.y = 0.0;
        }
        if let Some(z2) = world.zones.get_mut(&p2) {
            z2.x = 240.0;
            z2.y = 0.0;
        }
        for pid in [p1, p2] {
            if let Some(p) = world.players.get_mut(&pid) {
                p.spawn_protection_left = 0.0;
                p.energy = 2000.0;
            }
        }

        // Surround Defender HQ with a full ring of 6 live outer modules (high HP so we observe sustained fire)
        let mut outer_ids = Vec::new();
        for &(dq, dr) in &HEX_EDGE_DIRS {
            let (rx, ry) = hex_to_rel(dq, dr);
            let id = world.alloc_entity_id();
            outer_ids.push(id);
            world.buildings.push(Building {
                id,
                owner_id: p2,
                kind: 3,
                level: 3,
                meta: 1, // paused so no drones interfere
                rel_x: rx,
                rel_y: ry,
                hp: 1200,
                max_hp: 1200,
                angle: 0,
                cooldown_left: 0.0,
                invested_cost: 450.0,
                invested_trophies: 0.0,
                last_hit_by: None,
                last_hit_src: SRC_UNKNOWN,
                ruin_left: 0.0,
                repair_left_sec: 0.0,
                repair_total_sec: 0.0,
                repair_hp_left: 0,
                repair_hp_accum: 0.0,
            });
        }

        // Give Attacker a Lv3 Turret facing Defender
        let turret_id = world.alloc_entity_id();
        world.buildings.push(Building {
            id: turret_id,
            owner_id: p1,
            kind: 2,
            level: 3,
            meta: 0,
            rel_x: 58.0,
            rel_y: 0.0,
            hp: 860,
            max_hp: 860,
            angle: 0,
            cooldown_left: 0.0,
            invested_cost: 360.0,
            invested_trophies: 0.0,
            last_hit_by: None,
            last_hit_src: SRC_UNKNOWN,
            ruin_left: 0.0,
            repair_left_sec: 0.0,
            repair_total_sec: 0.0,
            repair_hp_left: 0,
            repair_hp_accum: 0.0,
        });

        // Give Attacker an Archer (ranged) and a Raider (melee)
        let archer_id = world.alloc_entity_id();
        world.units.push(Unit {
            id: archer_id,
            owner_id: p1,
            kind: 1,
            squad: 1,
            x: 70.0,
            y: 12.0,
            vx: 0.0,
            vy: 0.0,
            hp: 85,
            max_hp: 85,
            attack_cooldown_left: 0.0,
            last_hit_by: None,
            last_hit_src: SRC_UNKNOWN,
            regen_accum: 0.0,
            home_id: 0,
            knockback_vx: 0.0,
            knockback_vy: 0.0,
            target_id: 0,
            target_idx: 0,
            target_is_building: false,
            is_reinforce: false,
        });
        let raider_id = world.alloc_entity_id();
        world.units.push(Unit {
            id: raider_id,
            owner_id: p1,
            kind: 0,
            squad: 2,
            x: 120.0,
            y: -8.0,
            vx: 0.0,
            vy: 0.0,
            hp: 125,
            max_hp: 125,
            attack_cooldown_left: 0.0,
            last_hit_by: None,
            last_hit_src: SRC_UNKNOWN,
            regen_accum: 0.0,
            home_id: 0,
            knockback_vx: 0.0,
            knockback_vy: 0.0,
            target_id: 0,
            target_idx: 0,
            target_is_building: false,
            is_reinforce: false,
        });

        let defender_hq_id = world
            .buildings
            .iter()
            .find(|b| b.owner_id == p2 && b.kind == 0)
            .expect("defender HQ")
            .id;
        let defender_hq_max = world
            .buildings
            .iter()
            .find(|b| b.id == defender_hq_id)
            .unwrap()
            .max_hp;

        // Focus ALL three (Turret, Archer, Raider) explicitly on Defender's shielded HQ
        assert!(world
            .apply_command(
                p1,
                ClientMessage::SetBaseMoveOrFocus {
                    target_x: 240.0,
                    target_y: 0.0,
                    focus_building_id: defender_hq_id,
                },
            )
            .is_none());
        for sq in [1_u8, 2] {
            assert!(world
                .apply_command(
                    p1,
                    ClientMessage::SetSquadTarget {
                        squad: sq,
                        target_x: 240.0,
                        target_y: 0.0,
                        focus_building_id: defender_hq_id,
                    },
                )
                .is_none());
        }

        // Simulate 4 seconds (80 ticks): while all 6 outer modules are alive, HQ must take ZERO damage
        let mut saw_outer_damage = false;
        for _ in 0..80 {
            let _ = world.step(0.05);
            let outer_alive = world
                .buildings
                .iter()
                .filter(|b| outer_ids.contains(&b.id) && b.hp > 0)
                .count();
            let min_outer_hp = world
                .buildings
                .iter()
                .filter(|b| outer_ids.contains(&b.id))
                .map(|b| b.hp)
                .min()
                .unwrap_or(0);
            if min_outer_hp < 1200 {
                saw_outer_damage = true;
            }
            if outer_alive == 6 {
                let hq_hp = world
                    .buildings
                    .iter()
                    .find(|b| b.id == defender_hq_id)
                    .map(|b| b.hp)
                    .unwrap_or(0);
                assert_eq!(
                    hq_hp, defender_hq_max,
                    "Defender HQ took damage while all 6 outer shielding modules were still alive!"
                );
            }
        }
        assert!(
            saw_outer_damage,
            "Expected outer shielding module to take redirected LoS damage"
        );
    }
}
