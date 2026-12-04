use std::collections::HashMap;
use std::f32::consts::TAU;

use crate::spatial::raycast_first_enemy_building;
use crate::telemetry::{SRC_TURRET_1, SRC_TURRET_2, SRC_TURRET_3};
use crate::types::{EntityId, PlayerId, Projectile};

use super::super::World;

impl World {
    pub(in super::super) fn step_turrets(&mut self, dt: f32) {
        let mut new_projectiles: Vec<Projectile> = Vec::new();
        let mut turret_ready_ticks: u64 = 0;
        let mut turret_starved_ticks: u64 = 0;
        let mut los_total_shots: u64 = 0;
        let mut los_redirected_shots: u64 = 0;
        let mut player_energy: HashMap<PlayerId, f32> = self
            .players
            .iter()
            .map(|(&id, p)| (id, p.energy))
            .collect();
        // Track in-flight projectile damage per unit to prevent overkill energy waste
        let mut incoming_dmg: HashMap<EntityId, u32> = HashMap::new();
        for p in &self.projectiles {
            if !p.target_is_building && p.target_id != 0 {
                *incoming_dmg.entry(p.target_id).or_insert(0) += u32::from(p.damage);
            }
        }

        {
            let elapsed_sec = self.elapsed_sec;
            let config = &self.config;
            let zones = &self.zones;
            let players = &self.players;
            let units = &self.units;
            let unit_grid = &self.unit_grid;
            let building_grid = &self.building_grid;
            let building_snap = &self.building_world_snap;

            for b in &mut self.buildings {
                if b.kind != 2 {
                    continue;
                }
                if b.reconfig_left_sec > 0.0 {
                    b.reconfig_left_sec = (b.reconfig_left_sec - dt).max(0.0);
                    continue;
                }
                let turret_mode = b.meta & 0x03;
                let Some(lvl) = config.turret_mode_stats(b.level, turret_mode) else {
                    continue;
                };
                if lvl.fire_rate <= 0.0 || lvl.range <= 0.0 {
                    continue;
                }
                let Some(zone) = zones.get(&b.owner_id) else {
                    continue;
                };

                b.cooldown_left -= dt;
                if b.cooldown_left > 0.0 {
                    continue;
                }

                let owner_id = b.owner_id;
                let base_range = lvl.range;
                let bx = zone.x + b.rel_x;
                let by = zone.y + b.rel_y;

                let mut best_hp = u16::MAX;
                let mut best_dist2 = base_range * base_range;
                let mut target_info: Option<(EntityId, usize, bool, f32, f32)> = None;
                let mut was_los_redirected = false;

                // 0. Base focus target (SetBaseMoveOrFocus) with Shared Breach Target:
                // 1) If turret has clean LoS & range to focus_target -> shoot focus_target directly.
                // 2) Else if primary_blocker (first enemy module on my_hq -> focus_target) is in range & clean LoS ->
                //    concentrate all front turrets on primary_blocker for fast corridor breaching.
                // 3) Else if turret's own ray to focus_target hits another blocker in range -> shoot that blocker.
                // 4) Rear turrets out of range of focus/blockers fall through to standard anti-drone auto-defense.
                let focus_id = players
                    .get(&owner_id)
                    .map(|p| p.base_focus_building_id)
                    .unwrap_or(0);
                if focus_id != 0 {
                    if let Some((fb_id, f_owner, fx, fy, f_br, _f_hp, _)) = building_snap
                        .iter()
                        .flatten()
                        .copied()
                        .find(|b| b.0 == focus_id && b.5 > 0 && b.1 != owner_id)
                    {
                        let f_protected = f_owner != 0
                            && players
                                .get(&f_owner)
                                .is_some_and(|p| p.spawn_protection_left > 0.0);
                        if !f_protected {
                            let can_hit = |b_owner: PlayerId| {
                                b_owner == 0
                                    || !players
                                        .get(&b_owner)
                                        .is_some_and(|p| p.spawn_protection_left > 0.0)
                            };
                            let own_ray = raycast_first_enemy_building(
                                bx,
                                by,
                                fx,
                                fy,
                                owner_id,
                                0.0,
                                building_grid,
                                building_snap,
                                can_hit,
                            );
                            // Step 1: clean direct LoS to focus target
                            if let Some((hit_id, hit_idx, hx, hy, h_br, _)) = own_ray {
                                if hit_id == fb_id {
                                    let hd2 = (hx - bx) * (hx - bx) + (hy - by) * (hy - by);
                                    let reach = base_range + h_br;
                                    if hd2 <= reach * reach {
                                        target_info = Some((hit_id, hit_idx, true, hx, hy));
                                    }
                                }
                            } else {
                                let fd2 = (fx - bx) * (fx - bx) + (fy - by) * (fy - by);
                                let reach = base_range + f_br;
                                if fd2 <= reach * reach {
                                    if let Some(f_idx) = building_snap
                                        .iter()
                                        .position(|s| s.is_some_and(|x| x.0 == fb_id))
                                    {
                                        target_info = Some((fb_id, f_idx, true, fx, fy));
                                    }
                                }
                            }

                            // Step 2: Shared Breach Target (primary blocker on my_hq -> focus_target)
                            if target_info.is_none() {
                                if let Some((pb_id, pb_idx, pbx, pby, pb_r, _)) =
                                    raycast_first_enemy_building(
                                        zone.x,
                                        zone.y,
                                        fx,
                                        fy,
                                        owner_id,
                                        0.0,
                                        building_grid,
                                        building_snap,
                                        can_hit,
                                    )
                                {
                                    if pb_id != fb_id {
                                        let pd2 = (pbx - bx) * (pbx - bx) + (pby - by) * (pby - by);
                                        let reach = base_range + pb_r;
                                        if pd2 <= reach * reach {
                                            let pb_los = raycast_first_enemy_building(
                                                bx,
                                                by,
                                                pbx,
                                                pby,
                                                owner_id,
                                                0.0,
                                                building_grid,
                                                building_snap,
                                                can_hit,
                                            );
                                            if pb_los.is_none_or(|(id, _, _, _, _, _)| id == pb_id)
                                            {
                                                target_info =
                                                    Some((pb_id, pb_idx, true, pbx, pby));
                                                was_los_redirected = true;
                                            }
                                        }
                                    }
                                }
                            }

                            // Step 3: fallback to turret's own blocker on ray to focus_target
                            if target_info.is_none() {
                                if let Some((hit_id, hit_idx, hx, hy, h_br, _)) = own_ray {
                                    let hd2 = (hx - bx) * (hx - bx) + (hy - by) * (hy - by);
                                    let reach = base_range + h_br;
                                    if hd2 <= reach * reach {
                                        target_info = Some((hit_id, hit_idx, true, hx, hy));
                                        if hit_id != fb_id {
                                            was_los_redirected = true;
                                        }
                                    }
                                }
                            }
                        }
                    }
                }

                // 1. Immediate self-defense: enemy units within <= 65 px of base edge or turret
                if target_info.is_none() {
                    let close_zone_r2 = (zone.radius + 65.0) * (zone.radius + 65.0);
                    let close_turret_r2 = 65.0 * 65.0;
                    let mut urgent_hp = u16::MAX;
                    let mut urgent_d2 = base_range * base_range;
                    unit_grid.for_each_in_radius(bx, by, base_range, |ui, ux, uy, d2| {
                        let u = &units[ui];
                        if u.owner_id == owner_id || u.hp == 0 {
                            return;
                        }
                        if u32::from(u.hp) <= incoming_dmg.get(&u.id).copied().unwrap_or(0) {
                            return;
                        }
                        let zdx = ux - zone.x;
                        let zdy = uy - zone.y;
                        if d2 > close_turret_r2 && (zdx * zdx + zdy * zdy) > close_zone_r2 {
                            return;
                        }
                        if !(u.hp < urgent_hp || (u.hp == urgent_hp && d2 < urgent_d2)) {
                            return;
                        }
                        if u.owner_id != 0
                            && players
                                .get(&u.owner_id)
                                .is_some_and(|p| p.spawn_protection_left > 0.0)
                        {
                            return;
                        }
                        urgent_hp = u.hp;
                        urgent_d2 = d2;
                        target_info = Some((u.id, ui, false, ux, uy));
                    });
                }

                // 2. Siege priority: enemy HQ (kind=0) or enemy Turret (kind=2) in range
                if target_info.is_none() {
                    let mut best_siege_prio: u8 = u8::MAX;
                    let mut best_siege_d2 = base_range * base_range;
                    building_grid.for_each_in_radius(bx, by, base_range, |bi, tx, ty, d2| {
                        let Some((bid, b_owner, _, _, _, bhp, bkind)) = building_snap[bi] else {
                            return;
                        };
                        if b_owner == owner_id || bhp == 0 || (bkind != 0 && bkind != 2) {
                            return;
                        }
                        let prio: u8 = if bkind == 0 { 0 } else { 1 };
                        if prio > best_siege_prio || (prio == best_siege_prio && d2 >= best_siege_d2)
                        {
                            return;
                        }
                        if players
                            .get(&b_owner)
                            .is_some_and(|p| p.spawn_protection_left > 0.0)
                        {
                            return;
                        }
                        best_siege_prio = prio;
                        best_siege_d2 = d2;
                        target_info = Some((bid, bi, true, tx, ty));
                    });
                }

                // 3. Standard anti-unit targeting (lowest HP with overkill protection)
                if target_info.is_none() {
                    unit_grid.for_each_in_radius(bx, by, base_range, |ui, ux, uy, d2| {
                        let u = &units[ui];
                        if u.owner_id == owner_id || u.hp == 0 {
                            return;
                        }
                        if u32::from(u.hp) <= incoming_dmg.get(&u.id).copied().unwrap_or(0) {
                            return;
                        }
                        if !(u.hp < best_hp || (u.hp == best_hp && d2 < best_dist2)) {
                            return;
                        }
                        if u.owner_id != 0
                            && players
                                .get(&u.owner_id)
                                .is_some_and(|p| p.spawn_protection_left > 0.0)
                        {
                            return;
                        }
                        best_hp = u.hp;
                        best_dist2 = d2;
                        target_info = Some((u.id, ui, false, ux, uy));
                    });
                }

                // 4. Fallback: any remaining enemy building in range
                if target_info.is_none() {
                    building_grid.for_each_in_radius(bx, by, base_range, |bi, tx, ty, d2| {
                        if d2 > best_dist2 {
                            return;
                        }
                        let Some((bid, b_owner, _, _, _, bhp, _)) = building_snap[bi] else {
                            return;
                        };
                        if b_owner == owner_id
                            || bhp == 0
                            || players
                                .get(&b_owner)
                                .is_some_and(|p| p.spawn_protection_left > 0.0)
                        {
                            return;
                        }
                        best_dist2 = d2;
                        target_info = Some((bid, bi, true, tx, ty));
                    });
                }

                if let Some((mut target_id, mut target_idx, mut target_is_building, mut tx, mut ty)) =
                    target_info
                {
                    // Strict physical LoS check: enemy buildings always shield inner modules/HQ
                    if let Some((hit_id, hit_idx, hx, hy, _, _)) = raycast_first_enemy_building(
                        bx,
                        by,
                        tx,
                        ty,
                        owner_id,
                        0.0,
                        building_grid,
                        building_snap,
                        |b_owner| {
                            b_owner == 0
                                || !players
                                    .get(&b_owner)
                                    .is_some_and(|p| p.spawn_protection_left > 0.0)
                        },
                    ) {
                        if !target_is_building || hit_id != target_id {
                            target_id = hit_id;
                            target_idx = hit_idx;
                            target_is_building = true;
                            tx = hx;
                            ty = hy;
                            was_los_redirected = true;
                        }
                    }

                    let shot_cost = lvl.shot_cost;
                    turret_ready_ticks += 1;
                    if shot_cost > 0.0 {
                        let cur_e = player_energy.get(&owner_id).copied().unwrap_or(0.0);
                        if cur_e < shot_cost {
                            turret_starved_ticks += 1;
                            b.cooldown_left = 0.0;
                            continue;
                        }
                        player_energy.insert(owner_id, cur_e - shot_cost);
                    }
                    los_total_shots += 1;
                    if was_los_redirected {
                        los_redirected_shots += 1;
                    }
                    let fire_rate = lvl.fire_rate;
                    let base_dmg = lvl.damage;
                    let proj_speed = lvl.projectile_speed.max(120.0);
                    let splash_r = lvl.splash_radius.max(0.0);
                    let splash_ratio = lvl.splash_dmg_ratio.clamp(0.0, 1.0);
                    let b_dmg_mult = lvl.building_dmg_mult.max(0.1);
                    let (src_tag, proj_kind) = match turret_mode {
                        1 => (SRC_TURRET_2, 2), // Plasma
                        2 => (SRC_TURRET_3, 3), // Siege
                        _ => (SRC_TURRET_1, 0), // Autocannon
                    };

                    let dx = tx - bx;
                    let dy = ty - by;
                    let dist = (dx * dx + dy * dy).sqrt().max(0.001);
                    let flight_sec = (dist / proj_speed).clamp(0.02, 1.5);
                    let rad = dy.atan2(dx).rem_euclid(TAU);
                    b.angle = ((rad / TAU) * 255.0).round() as u8;
                    b.cooldown_left = 1.0 / fire_rate;
                    let target_owner = if target_is_building {
                        building_snap
                            .get(target_idx)
                            .and_then(|s| s.map(|bs| bs.1))
                            .unwrap_or(0)
                    } else {
                        units.get(target_idx).map(|tu| tu.owner_id).unwrap_or(0)
                    };
                    b.last_fire_target_owner = target_owner;
                    b.last_fire_elapsed = elapsed_sec;

                    let dmg_u16 = base_dmg.round() as u16;
                    if !target_is_building && target_id != 0 {
                        *incoming_dmg.entry(target_id).or_insert(0) += u32::from(dmg_u16);
                    }

                    new_projectiles.push(Projectile {
                        id: 0,
                        owner_id,
                        kind: proj_kind,
                        src_tag,
                        x: bx,
                        y: by,
                        vx: dx / flight_sec,
                        vy: dy / flight_sec,
                        target_x: tx,
                        target_y: ty,
                        target_id,
                        target_idx,
                        target_is_building,
                        damage: dmg_u16,
                        ttl: flight_sec,
                        splash_radius: splash_r,
                        splash_dmg_ratio: splash_ratio,
                        building_dmg_mult: b_dmg_mult,
                    });
                }
            }
        }

        for (pid, e) in player_energy {
            if let Some(p) = self.players.get_mut(&pid) {
                p.energy = e;
            }
        }

        if self.metrics_enabled {
            self.metrics.turret_ready_with_target_ticks += turret_ready_ticks;
            self.metrics.turret_starved_ticks += turret_starved_ticks;
            self.metrics.los_total_shots += los_total_shots;
            self.metrics.los_redirected_shots += los_redirected_shots;
        }
        if !new_projectiles.is_empty() {
            for p in &mut new_projectiles {
                p.id = self.alloc_entity_id();
            }
            self.projectiles.extend(new_projectiles);
        }
    }
}
