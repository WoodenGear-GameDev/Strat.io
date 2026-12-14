use crate::spatial::raycast_first_enemy_building;
use crate::types::{EntityId, PlayerId, SquadOrder, Unit};

use super::super::World;
use super::{
    BuildingTarget, PatrolZone, UnitStepCtx, UnitTarget, ORDER_LEASH_R, ORDER_SEARCH_R,
};

fn is_point_blocked_by_building(
    wx: f32,
    wy: f32,
    u_owner: PlayerId,
    my_r: f32,
    ignore_bid: EntityId,
    ctx: &UnitStepCtx<'_>,
) -> bool {
    let mut blocked = false;
    ctx.b_grid
        .for_each_in_radius_until(wx, wy, 48.0 + my_r, |bi, bx, by, _d2| {
            let Some((bid, b_owner, _, _, br, bhp, _)) = ctx.building_snapshot[bi] else {
                return true;
            };
            if bhp == 0
                || b_owner == u_owner
                || bid == ignore_bid
                || ctx.is_protected_for(u_owner, b_owner)
            {
                return true;
            }
            let min_d = br + my_r + 4.0;
            let dx = wx - bx;
            let dy = wy - by;
            if dx * dx + dy * dy < min_d * min_d {
                blocked = true;
                return false;
            }
            true
        });
    blocked
}

fn is_bypass_point_blocked(
    wx: f32,
    wy: f32,
    u_owner: PlayerId,
    my_r: f32,
    owner_is_hive: bool,
    ignore_bid: EntityId,
    ctx: &UnitStepCtx<'_>,
) -> bool {
    let max_r = (ctx.map_r - my_r).max(0.0);
    if wx * wx + wy * wy > max_r * max_r {
        return true;
    }
    if !owner_is_hive {
        for &(sz_owner, sx, sy, sr) in ctx.shielded_zones {
            if sz_owner == u_owner {
                continue;
            }
            let min_d = sr + my_r + 4.0;
            let dx = wx - sx;
            let dy = wy - sy;
            if dx * dx + dy * dy < min_d * min_d {
                return true;
            }
        }
    }
    is_point_blocked_by_building(wx, wy, u_owner, my_r, ignore_bid, ctx)
}

#[allow(clippy::too_many_arguments)]
fn resolve_building_los_or_bypass(
    u: &Unit,
    ctx: &UnitStepCtx<'_>,
    los_pad: f32,
    my_r: f32,
    owner_is_hive: bool,
    cand: BuildingTarget,
) -> (BuildingTarget, Option<(f32, f32)>) {
    let Some((h_bid, h_bi, h_bx, h_by, h_br, h_bkind)) = raycast_first_enemy_building(
        u.x,
        u.y,
        cand.3,
        cand.4,
        u.owner_id,
        los_pad,
        ctx.b_grid,
        ctx.building_snapshot,
        |b_owner| !ctx.is_protected_for(u.owner_id, b_owner),
    ) else {
        return (cand, None);
    };
    if h_bid == cand.0 {
        return (cand, None);
    }

    let adx = h_bx - u.x;
    let ady = h_by - u.y;
    let ad = adx.hypot(ady);
    let gdx = cand.3 - u.x;
    let gdy = cand.4 - u.y;
    let gd = gdx.hypot(gdy);
    if ad > 1.0 && gd > 1.0 {
        let ax = adx / ad;
        let ay = ady / ad;
        let px = -ay;
        let py = ax;
        let gx = gdx / gd;
        let gy = gdy / gd;
        let clear_pad = h_br + my_r + 14.0;
        let mut best_side: Option<(f32, f32, f32)> = None;

        for side in [1.0_f32, -1.0_f32] {
            let wx = h_bx + gx * (h_br * 0.42) + side * px * clear_pad;
            let wy = h_by + gy * (h_br * 0.42) + side * py * clear_pad;
            if owner_is_hive && (wx * wx + wy * wy) >= ctx.ring1_r2 {
                continue;
            }
            if (wx - u.x) * gx + (wy - u.y) * gy <= 0.0 {
                continue;
            }
            if is_bypass_point_blocked(wx, wy, u.owner_id, my_r, owner_is_hive, cand.0, ctx) {
                continue;
            }
            let los_after_bypass = raycast_first_enemy_building(
                wx,
                wy,
                cand.3,
                cand.4,
                u.owner_id,
                los_pad,
                ctx.b_grid,
                ctx.building_snapshot,
                |b_owner| !ctx.is_protected_for(u.owner_id, b_owner),
            );
            if los_after_bypass.is_some_and(|hit| hit.0 != cand.0) {
                continue;
            }
            let cost = (wx - u.x).hypot(wy - u.y) + (cand.3 - wx).hypot(cand.4 - wy);
            if best_side.is_none_or(|(_, _, bc)| cost < bc) {
                best_side = Some((wx, wy, cost));
            }
        }
        if let Some((wx, wy, _)) = best_side {
            return (cand, Some((wx, wy)));
        }
    }

    // Perimeter orbit around the target's base when the desired target module is on the side/back
    // across from HQ or front defenses, keeping HQ/side modules untouched while curving cleanly
    // around the base contour until unobstructed LoS opens onto `cand`.
    if let Some(&(bcx, bcy, base_r)) = ctx.base_patrol_circles.get(&cand.2) {
        let t_dx = cand.3 - bcx;
        let t_dy = cand.4 - bcy;
        let t_r = t_dx.hypot(t_dy);
        if t_r >= 18.0 {
            let u_dx = u.x - bcx;
            let u_dy = u.y - bcy;
            let u_r = u_dx.hypot(u_dy);
            if u_r > 1.0 {
                let theta_u = u_dy.atan2(u_dx);
                let theta_t = t_dy.atan2(t_dx);
                let mut dtheta = (theta_t - theta_u) % std::f32::consts::TAU;
                if dtheta > std::f32::consts::PI {
                    dtheta -= std::f32::consts::TAU;
                } else if dtheta < -std::f32::consts::PI {
                    dtheta += std::f32::consts::TAU;
                }
                let h_dx = h_bx - bcx;
                let h_dy = h_by - bcy;
                let h_center_or_side = if h_dx.hypot(h_dy) < 24.0 {
                    true
                } else {
                    let mut h_off = (theta_t - h_dy.atan2(h_dx)) % std::f32::consts::TAU;
                    if h_off > std::f32::consts::PI {
                        h_off -= std::f32::consts::TAU;
                    } else if h_off < -std::f32::consts::PI {
                        h_off += std::f32::consts::TAU;
                    }
                    h_off.abs() > 0.25
                };
                let min_stop_angle = if h_center_or_side { 0.16 } else { 0.28 };
                if dtheta.abs() > min_stop_angle {
                    let orbit_r = base_r + my_r + 18.0;
                    let sign = if dtheta.abs() > 2.6 {
                        if (u.id & 1) == 0 { 1.0_f32 } else { -1.0_f32 }
                    } else if dtheta >= 0.0 {
                        1.0_f32
                    } else {
                        -1.0_f32
                    };
                    let step = if u_r < orbit_r - 6.0 {
                        0.22
                    } else {
                        dtheta.abs().min(0.45)
                    };
                    let mut chosen: Option<(f32, f32)> = None;
                    for dir_sign in [sign, -sign] {
                        if dir_sign != sign && dtheta.abs() > 2.35 {
                            continue;
                        }
                        let next_theta = theta_u + dir_sign * step;
                        let wx = bcx + orbit_r * next_theta.cos();
                        let wy = bcy + orbit_r * next_theta.sin();
                        if owner_is_hive && (wx * wx + wy * wy) >= ctx.ring1_r2 {
                            continue;
                        }
                        if is_bypass_point_blocked(wx, wy, u.owner_id, my_r, owner_is_hive, 0, ctx) {
                            continue;
                        }
                        chosen = Some((wx, wy));
                        break;
                    }
                    if let Some(wp) = chosen {
                        return (cand, Some(wp));
                    }
                }
            }
        }
    }

    let h_owner = ctx.building_snapshot[h_bi].map(|s| s.1).unwrap_or(0);
    ((h_bid, h_bi, h_owner, h_bx, h_by, h_br, h_bkind), None)
}

/// Universal obstacle-avoidance steering for moving drones (chasing units, manual orders,
/// garrison rallies, returning home) so drones curve smoothly around obstructing bases/modules.
#[allow(clippy::too_many_arguments)]
pub(super) fn steer_around_buildings(
    u: &Unit,
    ctx: &UnitStepCtx<'_>,
    my_r: f32,
    owner_is_hive: bool,
    min_safe_r: f32,
    vx: f32,
    vy: f32,
    gx: f32,
    gy: f32,
) -> (f32, f32) {
    let v_mag = vx.hypot(vy);
    if v_mag <= 1.0 {
        return (vx, vy);
    }
    let goal_dist = (gx - u.x).hypot(gy - u.y);
    if goal_dist <= 20.0 {
        return (vx, vy);
    }
    let dir_x = vx / v_mag;
    let dir_y = vy / v_mag;
    let look = goal_dist.min(135.0);
    let mid_x = u.x + dir_x * (look * 0.5);
    let mid_y = u.y + dir_y * (look * 0.5);

    let mut best_proj = f32::INFINITY;
    let mut blocker: Option<(EntityId, PlayerId, f32, f32, f32)> = None;
    ctx.b_grid
        .for_each_in_radius(mid_x, mid_y, look * 0.5 + 56.0, |bi, abx, aby, _| {
            let Some((abid, b_owner, _, _, abr, bhp, _)) = ctx.building_snapshot[bi] else {
                return;
            };
            if bhp == 0 || b_owner == u.owner_id || ctx.is_protected_for(u.owner_id, b_owner) {
                return;
            }
            let to_ax = abx - u.x;
            let to_ay = aby - u.y;
            let proj = to_ax * dir_x + to_ay * dir_y;
            if proj <= -(abr + my_r) * 0.2 || proj >= look || proj >= goal_dist - 8.0 {
                return;
            }
            let lat = to_ax * (-dir_y) + to_ay * dir_x;
            if lat.abs() < abr + my_r + 12.0 && proj < best_proj {
                best_proj = proj;
                blocker = Some((abid, b_owner, abx, aby, abr));
            }
        });

    let Some((_abid, b_owner, abx, aby, abr)) = blocker else {
        return (vx, vy);
    };

    let valid_point = |wx: f32, wy: f32| -> bool {
        if owner_is_hive && (wx * wx + wy * wy) >= ctx.ring1_r2 {
            return false;
        }
        if min_safe_r > 0.0 {
            let sr = min_safe_r + 12.0;
            if (wx * wx + wy * wy) < sr * sr {
                return false;
            }
        }
        !is_bypass_point_blocked(wx, wy, u.owner_id, my_r, owner_is_hive, 0, ctx)
    };

    let px = -dir_y;
    let py = dir_x;
    let clear_pad = abr + my_r + 14.0;
    let mut best_wp: Option<(f32, f32, f32)> = None;
    for side in [1.0_f32, -1.0_f32] {
        let wx = abx + dir_x * (abr * 0.35) + side * px * clear_pad;
        let wy = aby + dir_y * (abr * 0.35) + side * py * clear_pad;
        if (wx - u.x) * dir_x + (wy - u.y) * dir_y <= 0.0 || !valid_point(wx, wy) {
            continue;
        }
        let cost = (wx - u.x).hypot(wy - u.y) + (gx - wx).hypot(gy - wy);
        if best_wp.is_none_or(|(_, _, bc)| cost < bc) {
            best_wp = Some((wx, wy, cost));
        }
    }

    if best_wp.is_none() {
        if let Some(&(bcx, bcy, base_r)) = ctx.base_patrol_circles.get(&b_owner) {
            let u_dx = u.x - bcx;
            let u_dy = u.y - bcy;
            let u_r = u_dx.hypot(u_dy);
            if u_r > 1.0 {
                let theta_u = u_dy.atan2(u_dx);
                let theta_g = (gy - bcy).atan2(gx - bcx);
                let mut dtheta = (theta_g - theta_u) % std::f32::consts::TAU;
                if dtheta > std::f32::consts::PI {
                    dtheta -= std::f32::consts::TAU;
                } else if dtheta < -std::f32::consts::PI {
                    dtheta += std::f32::consts::TAU;
                }
                let orbit_r = base_r + my_r + 18.0;
                let sign = if dtheta >= 0.0 { 1.0_f32 } else { -1.0_f32 };
                let step = if u_r < orbit_r - 6.0 {
                    0.22
                } else {
                    dtheta.abs().max(0.25).min(0.45)
                };
                for dir_sign in [sign, -sign] {
                    let nt = theta_u + dir_sign * step;
                    let wx = bcx + orbit_r * nt.cos();
                    let wy = bcy + orbit_r * nt.sin();
                    if valid_point(wx, wy) {
                        best_wp = Some((wx, wy, 0.0));
                        break;
                    }
                }
            }
        }
    }

    if let Some((wx, wy, _)) = best_wp {
        let d = (wx - u.x).hypot(wy - u.y);
        if d > 0.001 {
            return ((wx - u.x) / d * v_mag, (wy - u.y) / d * v_mag);
        }
    }
    (vx, vy)
}

impl World {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn find_unit_target_cached(
        cur_tick: u32,
        i: usize,
        u: &mut Unit,
        ctx: &UnitStepCtx<'_>,
        raw_order: Option<SquadOrder>,
        hold_course: bool,
        is_ranged: bool,
        unit_aggro_r: f32,
        attack_range: f32,
        my_r: f32,
        unit_hit_r: f32,
    ) -> UnitTarget {
        let should_rescan = ((cur_tick.wrapping_add(u.id)) & 3) == 0;
        // Include a 4 px physical projectile radius pad for ranged shots so rays cannot slip through
        // narrow vertex joints between adjacent outer buildings to snipe inner connecting modules.
        let los_pad = if is_ranged { 4.0 } else { my_r * 0.5 + 3.0 };
        let owner_is_hive = ctx.players.get(&u.owner_id).is_some_and(|p| p.is_hive);
        let patrol_zone = if u.owner_id != 0 && !owner_is_hive && u.squad == 0 && raw_order.is_none()
        {
            ctx.base_patrol_circles
                .get(&u.owner_id)
                .map(|&(bcx, bcy, br)| PatrolZone {
                    cx: bcx,
                    cy: bcy,
                    inner_r: br + 45.0,
                    def_r: br + 385.0,
                })
        } else {
            None
        };

        // Hives target enemy Generators (kind == 1) strictly inside Ring 1 ONLY for locked_owner of their active order.
        // Idle Hive garrison (locked_owner == 0) defends inside Ring 1 against invading enemy drones only.
        if owner_is_hive {
            let locked_owner = raw_order.map(|ro| ro.target_owner_id).unwrap_or(0);
            if locked_owner == 0 {
                if let Some(&(bcx, bcy, br)) = ctx.base_patrol_circles.get(&u.owner_id) {
                    let pz = PatrolZone {
                        cx: bcx,
                        cy: bcy,
                        inner_r: br + 120.0,
                        def_r: br + 385.0,
                    };
                    let mut best_u_edge = ctx.aggro_r;
                    let mut def_unit: Option<(EntityId, usize, f32, f32)> = None;
                    ctx.grid
                        .for_each_in_radius(u.x, u.y, ctx.aggro_r, |other_i, ox, oy, d2| {
                            if other_i == i || ox * ox + oy * oy >= ctx.ring1_r2 {
                                return;
                            }
                            let (other_id, other_owner, _, _, other_hp, _, other_r) =
                                ctx.unit_snapshot[other_i];
                            if other_owner == 0 || other_owner == u.owner_id || other_hp == 0 {
                                return;
                            }
                            if !ctx.is_patrol_unit_threat(other_i, u.owner_id, ox, oy, pz) {
                                return;
                            }
                            let max_d = best_u_edge + other_r + 0.01;
                            if d2 > max_d * max_d {
                                return;
                            }
                            let edge_d = (d2.sqrt() - other_r).max(0.0);
                            if edge_d <= best_u_edge {
                                best_u_edge = edge_d;
                                def_unit = Some((other_id, other_i, ox, oy));
                            }
                        });
                    if let Some((uid, idx, _, _)) = def_unit {
                        u.target_id = uid;
                        u.target_idx = idx;
                        u.target_is_building = false;
                        return UnitTarget {
                            unit: def_unit,
                            building: None,
                            bypass: None,
                            hold_course: false,
                        };
                    }

                    // W9: Self-defense against close turret-drop bases: if this Hive took damage from
                    // `last_attacker_id` within 12s and their buildings are within defense radius inside R1,
                    // send garrison to chew through their turrets / HQ instead of sitting AFK.
                    let active_attacker = ctx.players.get(&u.owner_id).and_then(|hp| {
                        if hp.last_attacker_id != 0
                            && (hp.survival_sec - hp.last_damaged_sec) < 12.0
                        {
                            Some(hp.last_attacker_id)
                        } else {
                            None
                        }
                    });
                    if let Some(att_id) = active_attacker {
                        let def_b_r = br + 420.0;
                        let def_b_r2 = def_b_r * def_b_r;
                        let mut best_prio: u8 = u8::MAX;
                        let mut best_edge = f32::MAX;
                        let mut def_b: Option<(
                            EntityId,
                            usize,
                            crate::types::PlayerId,
                            f32,
                            f32,
                            f32,
                            u8,
                        )> = None;
                        ctx.b_grid.for_each_in_radius(bcx, bcy, def_b_r, |bi, bx, by, d2| {
                            if d2 > def_b_r2 || (bx * bx + by * by) >= ctx.ring1_r2 {
                                return;
                            }
                            let Some((bid, b_owner, _, _, b_rad, bhp, bkind)) =
                                ctx.building_snapshot[bi]
                            else {
                                return;
                            };
                            if b_owner != att_id || bhp == 0 {
                                return;
                            }
                            let prio: u8 = match bkind {
                                2 => 0, // Turrets first
                                0 => 1, // HQ second
                                _ => 2,
                            };
                            let u_edge = ((bx - u.x).hypot(by - u.y) - b_rad).max(0.0);
                            if prio < best_prio || (prio == best_prio && u_edge < best_edge) {
                                best_prio = prio;
                                best_edge = u_edge;
                                def_b = Some((bid, bi, b_owner, bx, by, b_rad, bkind));
                            }
                        });
                        if let Some(cand) = def_b {
                            let (resolved, bypass) =
                                resolve_building_los_or_bypass(u, ctx, los_pad, my_r, true, cand);
                            if (resolved.3 * resolved.3 + resolved.4 * resolved.4) < ctx.ring1_r2 {
                                u.target_id = resolved.0;
                                u.target_idx = resolved.1;
                                u.target_is_building = true;
                                return UnitTarget {
                                    unit: None,
                                    building: Some(resolved),
                                    bypass,
                                    hold_course: false,
                                };
                            }
                        }
                    }
                }
                u.target_id = 0;
                return UnitTarget {
                    unit: None,
                    building: None,
                    bypass: None,
                    hold_course,
                };
            }
            // W4: Hive ranged drones (Archers) shoot back on the move at enemy drones inside Ring 1
            if is_ranged {
                let mut best_u_edge = attack_range;
                let mut ranged_u: Option<(EntityId, usize, f32, f32)> = None;
                ctx.grid
                    .for_each_in_radius(u.x, u.y, attack_range, |other_i, ox, oy, d2| {
                        if other_i == i || ox * ox + oy * oy >= ctx.ring1_r2 {
                            return;
                        }
                        let (other_id, other_owner, _, _, other_hp, _, other_r) =
                            ctx.unit_snapshot[other_i];
                        if other_owner == 0 || other_owner == u.owner_id || other_hp == 0 {
                            return;
                        }
                        let edge_d = (d2.sqrt() - other_r).max(0.0);
                        if edge_d <= best_u_edge {
                            best_u_edge = edge_d;
                            ranged_u = Some((other_id, other_i, ox, oy));
                        }
                    });
                if let Some((uid, idx, _, _)) = ranged_u {
                    u.target_id = uid;
                    u.target_idx = idx;
                    u.target_is_building = false;
                    return UnitTarget {
                        unit: ranged_u,
                        building: None,
                        bypass: None,
                        hold_course: true,
                    };
                }
            }
            let mut chosen_gen: Option<(EntityId, usize, crate::types::PlayerId, f32, f32, f32, u8)> =
                None;
            // Priority 1: explicit focused generator if still alive (and belongs to locked_owner inside Ring 1)
            if let Some(ro) = raw_order {
                if ro.focus_building_id != 0 {
                    if let Some((bi, (fb_id, f_owner, fx, fy, f_br, _f_hp, f_kind))) = ctx
                        .building_snapshot
                        .iter()
                        .enumerate()
                        .filter_map(|(idx, s)| s.map(|b| (idx, b)))
                        .find(|(_, b)| {
                            b.0 == ro.focus_building_id
                                && b.5 > 0
                                && b.1 == locked_owner
                                && b.6 == 1
                                && (b.2 * b.2 + b.3 * b.3) < ctx.ring1_r2
                        })
                    {
                        chosen_gen = Some((fb_id, bi, f_owner, fx, fy, f_br, f_kind));
                    }
                }
            }
            // Priority 2: nearest enemy generator of `locked_owner` within aggro range inside Ring 1
            if chosen_gen.is_none() {
                let mut best_edge = ctx.aggro_r;
                ctx.b_grid
                    .for_each_in_radius(u.x, u.y, ctx.aggro_r, |bi, bx, by, d2| {
                        let Some((bid, b_owner, _, _, br, bhp, bkind)) = ctx.building_snapshot[bi]
                        else {
                            return;
                        };
                        if b_owner != locked_owner
                            || bhp == 0
                            || bkind != 1
                            || (bx * bx + by * by) >= ctx.ring1_r2
                        {
                            return;
                        }
                        let edge_d = (d2.sqrt() - br).max(0.0);
                        if edge_d <= best_edge {
                            best_edge = edge_d;
                            chosen_gen = Some((bid, bi, b_owner, bx, by, br, bkind));
                        }
                    });
            }
            if let Some(cand) = chosen_gen {
                let (resolved, bypass) =
                    resolve_building_los_or_bypass(u, ctx, los_pad, my_r, true, cand);
                if (resolved.3 * resolved.3 + resolved.4 * resolved.4) < ctx.ring1_r2 {
                    u.target_id = resolved.0;
                    u.target_idx = resolved.1;
                    u.target_is_building = true;
                    return UnitTarget {
                        unit: None,
                        building: Some(resolved),
                        bypass,
                        hold_course: false,
                    };
                }
            }
            u.target_id = 0;
            return UnitTarget {
                unit: None,
                building: None,
                bypass: None,
                hold_course,
            };
        }

        // 0. Squad focus_building_id (SetSquadTarget): break through to the focused enemy building,
        // ignoring enemy drones; if blocked by another enemy module on the ray, chew through the blocker first.
        if let Some(&cand) = ctx.focus_targets.get(&(u.owner_id, u.squad)) {
            if !ctx.is_protected_for(u.owner_id, cand.2) {
                let (resolved, bypass) =
                    resolve_building_los_or_bypass(u, ctx, los_pad, my_r, false, cand);
                u.target_id = resolved.0;
                u.target_idx = resolved.1;
                u.target_is_building = true;
                return UnitTarget {
                    unit: None,
                    building: Some(resolved),
                    bypass,
                    hold_course: false,
                };
            }
            // Focused building is currently shielded: fly to target without aggroing on distractors
            u.target_id = 0;
            return UnitTarget {
                unit: None,
                building: None,
                bypass: None,
                hold_course: true,
            };
        }

        // 1. O(1) validation of cached target (avoids 75%+ of spatial queries).
        // Stay committed within chase/leash range until the target dies, raises a shield,
        // leaves the order leash, or the player issues a new command.
        let chase_r = (unit_aggro_r * 1.85).max(380.0);
        if u.target_id != 0 {
            if patrol_zone.is_some_and(|pz| {
                let d2 = (u.x - pz.cx) * (u.x - pz.cx) + (u.y - pz.cy) * (u.y - pz.cy);
                let lim = pz.def_r + 25.0;
                d2 > lim * lim
            }) {
                u.target_id = 0;
            }
        }
        if u.target_id != 0 {
            if !u.target_is_building {
                if hold_course && !is_ranged {
                    u.target_id = 0;
                } else if let Some(&(other_id, other_owner, ox, oy, other_hp, _, _other_r)) =
                    ctx.unit_snapshot.get(u.target_idx)
                {
                    let within_patrol = patrol_zone
                        .is_none_or(|pz| ctx.is_patrol_unit_threat(u.target_idx, u.owner_id, ox, oy, pz));
                    let within_order = hold_course
                        || raw_order.is_none_or(|o| {
                            let odx = ox - o.target_x;
                            let ody = oy - o.target_y;
                            odx * odx + ody * ody <= ORDER_LEASH_R * ORDER_LEASH_R
                        });
                    if within_patrol
                        && within_order
                        && other_id == u.target_id
                        && other_hp > 0
                        && other_owner != u.owner_id
                        && (other_owner == 0 || !ctx.is_protected_for(u.owner_id, other_owner))
                    {
                        let search_r = if hold_course { unit_hit_r } else { chase_r };
                        let dx = ox - u.x;
                        let dy = oy - u.y;
                        let in_range = dx * dx + dy * dy <= search_r * search_r;
                        if in_range {
                            if !should_rescan {
                                return UnitTarget {
                                    unit: Some((other_id, u.target_idx, ox, oy)),
                                    building: None,
                                    bypass: None,
                                    hold_course,
                                };
                            }
                        } else {
                            u.target_id = 0;
                        }
                    } else {
                        u.target_id = 0;
                    }
                } else {
                    u.target_id = 0;
                }
            } else if u.target_is_building {
                if let Some(Some((bid, b_owner, bx, by, br, bhp, bkind))) =
                    ctx.building_snapshot.get(u.target_idx).copied()
                {
                    let patrol_ok = patrol_zone.is_none_or(|pz| {
                        ctx.is_patrol_cached_building_valid(
                            u.target_idx,
                            u.owner_id,
                            b_owner,
                            bx,
                            by,
                            br,
                            pz,
                        )
                    });
                    let within_order = raw_order.is_none_or(|o| {
                        let odx = bx - o.target_x;
                        let ody = by - o.target_y;
                        let lim = ORDER_LEASH_R + br;
                        odx * odx + ody * ody <= lim * lim
                    });
                    if patrol_ok
                        && within_order
                        && bid == u.target_id
                        && bhp > 0
                        && b_owner != u.owner_id
                        && !ctx.is_protected_for(u.owner_id, b_owner)
                    {
                        let dx = bx - u.x;
                        let dy = by - u.y;
                        let lim = chase_r + br;
                        let valid = !hold_course && (dx * dx + dy * dy <= lim * lim);
                        if valid {
                            let (resolved, bypass) = resolve_building_los_or_bypass(
                                u,
                                ctx,
                                los_pad,
                                my_r,
                                false,
                                (bid, u.target_idx, b_owner, bx, by, br, bkind),
                            );
                            if !should_rescan {
                                if patrol_zone.is_none_or(|pz| {
                                    ctx.is_patrol_cached_building_valid(
                                        resolved.1,
                                        u.owner_id,
                                        resolved.2,
                                        resolved.3,
                                        resolved.4,
                                        resolved.5,
                                        pz,
                                    )
                                }) {
                                    u.target_id = resolved.0;
                                    u.target_idx = resolved.1;
                                    u.target_is_building = true;
                                    return UnitTarget {
                                        unit: None,
                                        building: Some(resolved),
                                        bypass,
                                        hold_course: false,
                                    };
                                }
                                u.target_id = 0;
                                return UnitTarget {
                                    unit: None,
                                    building: None,
                                    bypass: None,
                                    hold_course,
                                };
                            }
                        } else {
                            u.target_id = 0;
                        }
                    } else {
                        u.target_id = 0;
                    }
                } else {
                    u.target_id = 0;
                }
            } else {
                u.target_id = 0;
            }
        }

        let target = Self::find_unit_target(
            i,
            u,
            ctx,
            raw_order,
            patrol_zone,
            hold_course,
            is_ranged,
            unit_aggro_r,
            attack_range,
            my_r,
            unit_hit_r,
        );

        if target.hold_course {
            // Ranged march-by shots do not lock target_id so the unit stays on course cleanly.
            u.target_id = 0;
        } else if let Some((uid, idx, _, _)) = target.unit {
            u.target_id = uid;
            u.target_idx = idx;
            u.target_is_building = false;
        } else if let Some((bid, idx, _, _, _, _, _)) = target.building {
            u.target_id = bid;
            u.target_idx = idx;
            u.target_is_building = true;
        } else {
            u.target_id = 0;
        }
        target
    }

    #[allow(clippy::too_many_arguments)]
    fn find_unit_target(
        i: usize,
        u: &Unit,
        ctx: &UnitStepCtx<'_>,
        raw_order: Option<SquadOrder>,
        patrol_zone: Option<PatrolZone>,
        hold_course: bool,
        is_ranged: bool,
        unit_aggro_r: f32,
        _attack_range: f32,
        my_r: f32,
        unit_hit_r: f32,
    ) -> UnitTarget {
        let mut best_edge_dist = unit_aggro_r;
        let mut target_unit: Option<(EntityId, usize, f32, f32)> = None;
        let mut target_building: Option<BuildingTarget> = None;

        let titan_building_prio = patrol_zone.is_none()
            && u.kind == 2
            && u.owner_id != 0
            && !hold_course;

        // 1. Titan siege role: prioritize enemy buildings (Turrets -> HQ -> others)
        if titan_building_prio {
            let mut best_prio: u8 = u8::MAX;
            let mut best_b_edge = unit_aggro_r;
            ctx.b_grid
                .for_each_in_radius(u.x, u.y, unit_aggro_r, |bi, bx, by, d2| {
                    let Some((bid, b_owner, _, _, br, bhp, bkind)) = ctx.building_snapshot[bi]
                    else {
                        return;
                    };
                    if b_owner == u.owner_id || bhp == 0 {
                        return;
                    }
                    if let Some(o) = raw_order {
                        let odx = bx - o.target_x;
                        let ody = by - o.target_y;
                        let lim = ORDER_SEARCH_R + br;
                        if odx * odx + ody * ody > lim * lim {
                            return;
                        }
                    }
                    if ctx.is_protected_for(u.owner_id, b_owner) {
                        return;
                    }
                    let prio: u8 = match bkind {
                        2 => 0,
                        0 => 1,
                        _ => 2,
                    };
                    let edge_d = (d2.sqrt() - br).max(0.0);
                    if edge_d <= unit_aggro_r
                        && (prio < best_prio || (prio == best_prio && edge_d < best_b_edge))
                    {
                        best_prio = prio;
                        best_b_edge = edge_d;
                        target_building = Some((bid, bi, b_owner, bx, by, br, bkind));
                    }
                });
        }

        // 2. Unit search by role (while en route: only ranged units fire back within attack range)
        let titan_in_b_hit = target_building.is_some_and(|(_, _, _, bx, by, br, _)| {
            let dx = bx - u.x;
            let dy = by - u.y;
            let hit_d = my_r + br + 8.0;
            dx * dx + dy * dy <= hit_d * hit_d
        });
        let unit_search_r = if hold_course {
            if is_ranged { unit_hit_r } else { 0.0 }
        } else if titan_building_prio && target_building.is_some() {
            if titan_in_b_hit {
                0.0
            } else {
                45.0
            }
        } else if patrol_zone.is_some() {
            unit_aggro_r
        } else if u.kind == 0 {
            unit_aggro_r.min(85.0)
        } else {
            unit_aggro_r
        };

        if unit_search_r > 0.0 {
            let mut best_u_edge = unit_search_r;
            ctx.grid
                .for_each_in_radius(u.x, u.y, unit_search_r, |other_i, ox, oy, d2| {
                    if other_i == i {
                        return;
                    }
                    let (other_id, other_owner, _, _, other_hp, _, other_r) =
                        ctx.unit_snapshot[other_i];
                    if other_owner == u.owner_id || other_hp == 0 {
                        return;
                    }
                    let max_d = if hold_course {
                        best_u_edge + 0.01
                    } else {
                        best_u_edge + other_r + 0.01
                    };
                    if d2 > max_d * max_d {
                        return;
                    }
                    if !hold_course {
                        if let Some(o) = raw_order {
                            let odx = ox - o.target_x;
                            let ody = oy - o.target_y;
                            if odx * odx + ody * ody > ORDER_SEARCH_R * ORDER_SEARCH_R {
                                return;
                            }
                        }
                    }
                    if let Some(pz) = patrol_zone {
                        if !ctx.is_patrol_unit_threat(other_i, u.owner_id, ox, oy, pz) {
                            return;
                        }
                    }
                    if other_owner != 0 && ctx.is_protected_for(u.owner_id, other_owner) {
                        return;
                    }
                    let edge_d = if hold_course {
                        d2.sqrt()
                    } else {
                        (d2.sqrt() - other_r).max(0.0)
                    };
                    if edge_d <= best_u_edge {
                        best_u_edge = edge_d;
                        target_unit = Some((other_id, other_i, ox, oy));
                    }
                });
            if target_unit.is_some() {
                best_edge_dist = best_u_edge;
                target_building = None;
            }
        }

        // 3. Building search for non-Titan units (never while en route)
        if !titan_building_prio
            && u.owner_id != 0
            && target_unit.is_none()
            && (patrol_zone.is_some() || !hold_course)
        {
            ctx.b_grid
                .for_each_in_radius(u.x, u.y, unit_aggro_r, |bi, bx, by, d2| {
                    let Some((bid, b_owner, _, _, br, bhp, bkind)) = ctx.building_snapshot[bi]
                    else {
                        return;
                    };
                    if b_owner == u.owner_id || bhp == 0 {
                        return;
                    }
                    if let Some(pz) = patrol_zone {
                        if !ctx.is_patrol_turret_threat(bi, u.owner_id, bx, by, br, pz) {
                            return;
                        }
                    }
                    let max_d = best_edge_dist + br + 0.01;
                    if d2 > max_d * max_d {
                        return;
                    }
                    if let Some(o) = raw_order {
                        let odx = bx - o.target_x;
                        let ody = by - o.target_y;
                        let lim = ORDER_SEARCH_R + br;
                        if odx * odx + ody * ody > lim * lim {
                            return;
                        }
                    }
                    if ctx.is_protected_for(u.owner_id, b_owner) {
                        return;
                    }
                    let edge_d = (d2.sqrt() - br).max(0.0);
                    if edge_d <= best_edge_dist {
                        best_edge_dist = edge_d;
                        target_building = Some((bid, bi, b_owner, bx, by, br, bkind));
                    }
                });
        }

        // Physical LoS enforcement: bypass around single obstructing neighbor if an open flank
        // gives unobstructed view of target_building; otherwise chew through the blocker directly.
        let mut bypass = None;
        if let Some(cand) = target_building {
            let los_pad = if is_ranged { 4.0 } else { my_r * 0.5 + 3.0 };
            let (resolved, bp) = resolve_building_los_or_bypass(u, ctx, los_pad, my_r, false, cand);
            target_building = Some(resolved);
            bypass = bp;
        }

        UnitTarget {
            unit: target_unit,
            building: target_building,
            bypass,
            hold_course,
        }
    }
}
