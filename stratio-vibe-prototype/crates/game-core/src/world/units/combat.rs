use std::collections::HashMap;

use crate::telemetry::DST_BUILDING_OFFSET;
use crate::types::{EntityId, PlayerId, Projectile, Unit};

use super::super::hex::polar_move_dir;
use super::super::World;
use super::{UnitSnap, UnitStepCtx, UnitTarget};

impl World {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn resolve_unit_combat(
        u: &mut Unit,
        target: &UnitTarget,
        speed: f32,
        damage: u16,
        unit_cd: f32,
        attack_range: f32,
        is_ranged: bool,
        my_r: f32,
        unit_hit_r: f32,
        unit_proj_speed: f32,
        unit_recoil: f32,
        unit_bounce_b: f32,
        raider_fort_mult: f32,
        raider_gen_mult: f32,
        min_safe_r: f32,
        elapsed_sec: f32,
        unit_snapshot: &[UnitSnap],
        new_projectiles: &mut Vec<Projectile>,
        unit_damage_events: &mut Vec<(usize, u16, PlayerId, u8)>,
        building_damage_events: &mut Vec<(usize, u16, PlayerId, u8)>,
    ) -> (f32, f32) {
        let mut vx = 0.0_f32;
        let mut vy = 0.0_f32;

        if let Some((tid, ti, tx, ty)) = target.unit {
            let dx = tx - u.x;
            let dy = ty - u.y;
            let d2 = dx * dx + dy * dy;
            let hit_dist = unit_hit_r;
            if d2 <= hit_dist * hit_dist {
                if u.attack_cooldown_left <= 0.0 {
                    if is_ranged && d2 > 0.000001 {
                        let dist = d2.sqrt();
                        let p_speed = unit_proj_speed.max(1.0);
                        let flight_sec = (dist / p_speed).clamp(0.02, 1.0);
                        new_projectiles.push(Projectile {
                            id: 0,
                            owner_id: u.owner_id,
                            kind: 2,
                            src_tag: u.kind,
                            x: u.x,
                            y: u.y,
                            vx: dx / flight_sec,
                            vy: dy / flight_sec,
                            target_x: tx,
                            target_y: ty,
                            target_id: tid,
                            target_idx: ti,
                            target_is_building: false,
                            damage,
                            ttl: flight_sec,
                            splash_radius: 0.0,
                            splash_dmg_ratio: 0.0,
                            building_dmg_mult: 1.0,
                        });
                    } else {
                        unit_damage_events.push((ti, damage, u.owner_id, u.kind));
                        if !target.hold_course && d2 > 0.000001 {
                            let dist = d2.sqrt();
                            let recoil = unit_recoil;
                            u.knockback_vx = -(dx / dist) * recoil;
                            u.knockback_vy = -(dy / dist) * recoil;
                        }
                    }
                    if let Some(&(_, t_owner, _, _, _, _, _)) = unit_snapshot.get(ti) {
                        u.last_attack_target_owner = t_owner;
                        u.last_attack_elapsed = elapsed_sec;
                    }
                    u.attack_cooldown_left = unit_cd;
                }
            } else if !target.hold_course && d2 > 0.000001 {
                let (dir_x, dir_y) = polar_move_dir(u.x, u.y, tx, ty, min_safe_r);
                vx = dir_x * speed;
                vy = dir_y * speed;
            }
        } else if let Some((wx, wy)) = target.bypass {
            let dx = wx - u.x;
            let dy = wy - u.y;
            let d2 = dx * dx + dy * dy;
            if d2 > 0.000001 {
                let (dir_x, dir_y) = polar_move_dir(u.x, u.y, wx, wy, min_safe_r);
                vx = dir_x * speed;
                vy = dir_y * speed;
            }
        } else if let Some((bid, bi, b_owner, bx, by, br, bkind)) = target.building {
            let dx = bx - u.x;
            let dy = by - u.y;
            let d2 = dx * dx + dy * dy;
            let hit_dist = if is_ranged {
                attack_range + br
            } else {
                my_r + br + 6.0
            };
            if d2 <= hit_dist * hit_dist {
                if u.attack_cooldown_left <= 0.0 {
                    let is_attractor = b_owner == 0 && bkind == 6;
                    let b_dmg = if u.kind == 0 {
                        if is_attractor || matches!(bkind, 0 | 2 | 5) {
                            // Raider: raider_fort_mult (-45%) vs fortified HQ/Turrets/Nodes/Attractors
                            ((f32::from(damage) * raider_fort_mult).round() as u16).max(1)
                        } else if bkind == 1 {
                            // Raider: raider_gen_mult (+15%) vs Generators
                            (f32::from(damage) * raider_gen_mult).round() as u16
                        } else {
                            // 100% vs Factories (kind 3) & player Engines (kind 6, owner != 0)
                            damage
                        }
                    } else {
                        damage
                    };
                    if is_ranged && d2 > 0.000001 {
                        let dist = d2.sqrt();
                        let p_speed = unit_proj_speed.max(1.0);
                        let flight_sec = (dist / p_speed).clamp(0.02, 1.0);
                        new_projectiles.push(Projectile {
                            id: 0,
                            owner_id: u.owner_id,
                            kind: 2,
                            src_tag: u.kind,
                            x: u.x,
                            y: u.y,
                            vx: dx / flight_sec,
                            vy: dy / flight_sec,
                            target_x: bx,
                            target_y: by,
                            target_id: bid,
                            target_idx: bi,
                            target_is_building: true,
                            damage: b_dmg,
                            ttl: flight_sec,
                            splash_radius: 0.0,
                            splash_dmg_ratio: 0.0,
                            building_dmg_mult: 1.0,
                        });
                    } else {
                        building_damage_events.push((bi, b_dmg, u.owner_id, u.kind));
                        if !target.hold_course && d2 > 0.000001 {
                            let dist = d2.sqrt();
                            let bounce = unit_bounce_b;
                            u.knockback_vx = -(dx / dist) * bounce;
                            u.knockback_vy = -(dy / dist) * bounce;
                        }
                    }
                    u.last_attack_target_owner = b_owner;
                    u.last_attack_elapsed = elapsed_sec;
                    u.attack_cooldown_left = unit_cd;
                }
            } else if !target.hold_course && d2 > 0.000001 {
                let (dir_x, dir_y) = polar_move_dir(u.x, u.y, bx, by, min_safe_r);
                vx = dir_x * speed;
                vy = dir_y * speed;
            }
        }

        (vx, vy)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn resolve_unit_collisions(
        i: usize,
        u: &mut Unit,
        ctx: &UnitStepCtx<'_>,
        my_r: f32,
        max_sep_query: f32,
        max_b_coll_r: f32,
        coll_bounce_building: f32,
        strict_manual: bool,
        target_bid: EntityId,
        is_bypassing: bool,
    ) {
        let ux0 = u.x;
        let uy0 = u.y;
        let mut sep_hits = 0_u8;
        ctx.grid
            .for_each_in_radius_until(ux0, uy0, max_sep_query, |other_i, ox, oy, _d2| {
                if other_i == i {
                    return true;
                }
                let (_, other_owner, _, _, other_hp, other_kind, other_r) =
                    ctx.unit_snapshot[other_i];
                if other_hp == 0 {
                    return true;
                }
                let min_pair = my_r + other_r + 2.5;
                let dx = u.x - ox;
                let dy = u.y - oy;
                let d2 = dx * dx + dy * dy;
                if d2 < min_pair * min_pair {
                    let dist = d2.sqrt();
                    let (nx, ny) = if dist > 0.001 {
                        (dx / dist, dy / dist)
                    } else {
                        (1.0, 0.0)
                    };
                    let overlap = min_pair - dist;
                    u.x += nx * overlap * 0.52;
                    u.y += ny * overlap * 0.52;

                    if other_owner != u.owner_id {
                        let mass_factor = if other_kind == 2 && u.kind != 2 {
                            1.45
                        } else if u.kind == 2 && other_kind != 2 {
                            0.45
                        } else {
                            1.0
                        };
                        let imp = 190.0 * mass_factor;
                        u.knockback_vx += nx * imp * 0.45;
                        u.knockback_vy += ny * imp * 0.45;
                    }
                    sep_hits += 1;
                    if sep_hits >= 6 {
                        return false;
                    }
                }
                true
            });

        for _pass in 0..3 {
            let ux1 = u.x;
            let uy1 = u.y;
            let mut pushed = false;
            ctx.b_grid
                .for_each_in_radius(ux1, uy1, max_b_coll_r, |bi, bx, by, _d2| {
                    let Some((bid, b_owner, _, _, br, bhp, _)) = ctx.building_snapshot[bi] else {
                        return;
                    };
                    if bhp == 0 || b_owner == u.owner_id {
                        return;
                    }
                    let min_b_dist = br + my_r + 2.0;
                    let dx = u.x - bx;
                    let dy = u.y - by;
                    let d2 = dx * dx + dy * dy;
                    if d2 < min_b_dist * min_b_dist {
                        let dist = d2.sqrt();
                        let (nx, ny) = if dist > 0.001 {
                            (dx / dist, dy / dist)
                        } else {
                            (1.0, 0.0)
                        };
                        u.x = bx + nx * min_b_dist;
                        u.y = by + ny * min_b_dist;
                        pushed = true;

                        let radial_kb = u.knockback_vx * nx + u.knockback_vy * ny;
                        let is_target_b = !is_bypassing && target_bid != 0 && bid == target_bid;
                        if !strict_manual && is_target_b {
                            let bounce = coll_bounce_building;
                            if radial_kb < bounce {
                                let add = bounce - radial_kb;
                                u.knockback_vx += nx * add;
                                u.knockback_vy += ny * add;
                            }
                        } else if radial_kb < 0.0 {
                            u.knockback_vx -= nx * radial_kb;
                            u.knockback_vy -= ny * radial_kb;
                        }
                    }
                });
            if !pushed {
                break;
            }
        }
    }

    pub(super) fn apply_unit_damage_events(
        &mut self,
        unit_damage_events: Vec<(usize, u16, PlayerId, u8)>,
        building_damage_events: Vec<(usize, u16, PlayerId, u8)>,
    ) {
        if unit_damage_events.is_empty() && building_damage_events.is_empty() {
            return;
        }

        let ring1_r = self.config.world.ring1_radius;
        let ring2_r = self.config.world.ring2_radius;
        let mut tlog = self.telemetry.take();
        let owner_rings: HashMap<PlayerId, u8> = if tlog.is_some() {
            self.zones
                .iter()
                .map(|(&pid, z)| {
                    (
                        pid,
                        Self::ring_for_radius_with(
                            (z.x * z.x + z.y * z.y).sqrt(),
                            ring1_r,
                            ring2_r,
                        ),
                    )
                })
                .collect()
        } else {
            HashMap::new()
        };

        let mut damaged_owners: HashMap<PlayerId, PlayerId> = HashMap::new();
        let mut hq_dmg_by_owner: Vec<(PlayerId, u32, bool)> = Vec::new();
        let mut metric_dmg: Vec<(PlayerId, u8, u16)> = Vec::new();
        let record_metrics = self.metrics_enabled;
        {
            let units = &mut self.units;
            let buildings = &mut self.buildings;
            let attractor_damage = &mut self.attractor_damage;

            for (ti, dmg, attacker, src_kind) in unit_damage_events {
                if let Some(target) = units.get_mut(ti) {
                    let dealt = target.hp.min(dmg);
                    target.hp = target.hp.saturating_sub(dmg);
                    target.last_hit_by = Some(attacker);
                    target.last_hit_src = src_kind;
                    if record_metrics && dealt > 0 {
                        metric_dmg.push((attacker, src_kind, dealt));
                    }
                    if target.owner_id != 0 {
                        damaged_owners.insert(target.owner_id, attacker);
                    }
                    if let Some(tl) = tlog.as_mut() {
                        let sr = owner_rings.get(&attacker).copied().unwrap_or(0);
                        let dr = Self::ring_for_radius_with(
                            (target.x * target.x + target.y * target.y).sqrt(),
                            ring1_r,
                            ring2_r,
                        );
                        tl.log_damage(src_kind, target.kind, sr, dr, dealt);
                    }
                }
            }
            for (bi, dmg, attacker, src_kind) in building_damage_events {
                if let Some(target) = buildings.get_mut(bi) {
                    let dealt = target.hp.min(u32::from(dmg)) as u16;
                    target.hp = target.hp.saturating_sub(u32::from(dmg));
                    target.last_hit_by = Some(attacker);
                    target.last_hit_src = src_kind;
                    if record_metrics && dealt > 0 {
                        metric_dmg.push((attacker, src_kind, dealt));
                    }
                    if target.owner_id == 0 && target.kind == 6 && dealt > 0 {
                        *attractor_damage
                            .entry(target.id)
                            .or_default()
                            .entry(attacker)
                            .or_insert(0) += u32::from(dealt);
                    } else if target.owner_id != 0 {
                        damaged_owners.insert(target.owner_id, attacker);
                        if target.kind == 0 && dealt > 0 {
                            hq_dmg_by_owner.push((target.owner_id, u32::from(dealt), false));
                        }
                    }
                    if let Some(tl) = tlog.as_mut() {
                        let sr = owner_rings.get(&attacker).copied().unwrap_or(0);
                        let dr = owner_rings.get(&target.owner_id).copied().unwrap_or(1);
                        tl.log_damage(src_kind, DST_BUILDING_OFFSET + target.kind, sr, dr, dealt);
                    }
                }
            }
        }
        if record_metrics && !metric_dmg.is_empty() {
            for (attacker, src_kind, dealt) in metric_dmg {
                if let Some(ap) = self.players.get(&attacker) {
                    if ap.is_bot && !ap.is_hive {
                        let p_idx = usize::from(ap.bot_archetype)
                            .min(crate::metrics::NUM_BOT_PROFILES - 1);
                        let s_idx = match src_kind {
                            0 => 0,
                            1 => 1,
                            2 => 2,
                            _ => 0,
                        };
                        self.metrics.profile_dmg_by_src[p_idx][s_idx] += u64::from(dealt);
                    }
                }
            }
        }
        for (pid, dmg, is_turret) in hq_dmg_by_owner {
            if let Some(pl) = self.players.get_mut(&pid) {
                if is_turret {
                    pl.hq_turret_dmg_taken = pl.hq_turret_dmg_taken.saturating_add(dmg);
                } else {
                    pl.hq_drone_dmg_taken = pl.hq_drone_dmg_taken.saturating_add(dmg);
                }
            }
        }
        for (pid, attacker) in damaged_owners {
            if let Some(pl) = self.players.get_mut(&pid) {
                pl.last_damaged_sec = pl.survival_sec;
                if attacker != 0 && attacker != pid {
                    pl.last_attacker_id = attacker;
                }
            }
        }
        self.telemetry = tlog;
    }
}
