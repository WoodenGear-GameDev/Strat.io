use std::collections::HashMap;

use crate::spatial::raycast_first_enemy_building;
use crate::telemetry::DST_BUILDING_OFFSET;
use crate::types::PlayerId;

use super::super::World;

impl World {
    pub(in super::super) fn step_projectiles(&mut self, dt: f32) {
        if self.projectiles.is_empty() {
            return;
        }

        let ring1_r = self.config.world.ring1_radius;
        let ring2_r = self.config.world.ring2_radius;
        let turret_b_mult = self.config.world.turret_building_dmg_mult.max(0.1);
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
            let unit_grid = &self.unit_grid;
            let building_grid = &self.building_grid;
            let unit_snap = &mut self.unit_world_snap;
            let building_snap = &mut self.building_world_snap;
            let units = &mut self.units;
            let buildings = &mut self.buildings;
            let projectiles = &mut self.projectiles;
            let players = &self.players;
            let attractor_damage = &mut self.attractor_damage;
            let hive_hq_damage = &mut self.hive_hq_damage;

            projectiles.retain_mut(|p| {
                let prev_x = p.x;
                let prev_y = p.y;
                p.ttl -= dt;
                let step_dt = if p.ttl > 0.0 { dt } else { (dt + p.ttl).max(0.0) };
                let next_x = if p.ttl > 0.0 { prev_x + p.vx * step_dt } else { p.target_x };
                let next_y = if p.ttl > 0.0 { prev_y + p.vy * step_dt } else { p.target_y };

                let shooter_is_hive = players.get(&p.owner_id).is_some_and(|pl| pl.is_hive);

                // Plasma ball lightning (T2): pierces units and buildings, dealing periodic radiation aura ticks
                if p.src_tag == crate::telemetry::SRC_TURRET_2 {
                    p.x = next_x;
                    p.y = next_y;
                    p.aura_tick_acc += step_dt;
                    const AURA_TICK_SEC: f32 = 0.20;
                    while p.aura_tick_acc >= AURA_TICK_SEC && p.splash_radius > 0.0 {
                        p.aura_tick_acc -= AURA_TICK_SEC;
                        let unit_tick_dmg =
                            (f32::from(p.damage) * AURA_TICK_SEC).round().max(1.0) as u16;
                        unit_grid.for_each_in_radius(
                            p.x,
                            p.y,
                            p.splash_radius,
                            |ui, ux, uy, _d2| {
                                let u = &mut units[ui];
                                if u.owner_id == p.owner_id || u.hp == 0 {
                                    return;
                                }
                                if !shooter_is_hive
                                    && u.owner_id != 0
                                    && players
                                        .get(&u.owner_id)
                                        .is_some_and(|pl| pl.spawn_protection_left > 0.0)
                                {
                                    return;
                                }
                                let dealt = u.hp.min(unit_tick_dmg);
                                u.hp = u.hp.saturating_sub(unit_tick_dmg);
                                unit_snap[ui].4 = u.hp;
                                u.last_hit_by = Some(p.owner_id);
                                u.last_hit_src = p.src_tag;
                                if record_metrics && dealt > 0 {
                                    metric_dmg.push((p.owner_id, p.src_tag, dealt));
                                }
                                if u.owner_id != 0 {
                                    damaged_owners.insert(u.owner_id, p.owner_id);
                                }
                                if let Some(tl) = tlog.as_mut() {
                                    let sr = owner_rings.get(&p.owner_id).copied().unwrap_or(0);
                                    let dr = Self::ring_for_radius_with(
                                        (ux * ux + uy * uy).sqrt(),
                                        ring1_r,
                                        ring2_r,
                                    );
                                    tl.log_damage(p.src_tag, u.kind, sr, dr, dealt);
                                }
                            },
                        );

                        let b_tick_dmg = (f32::from(p.damage)
                            * AURA_TICK_SEC
                            * p.building_dmg_mult.max(0.05))
                        .round()
                        .max(1.0) as u16;
                        let b_search_r = p.splash_radius + 32.0;
                        building_grid.for_each_in_radius(
                            p.x,
                            p.y,
                            b_search_r,
                            |bi, bx, by, d2| {
                                let Some((_, b_owner, _, _, br, bhp, _)) = building_snap[bi] else {
                                    return;
                                };
                                if b_owner == p.owner_id || bhp == 0 {
                                    return;
                                }
                                let reach = p.splash_radius + br;
                                if d2 > reach * reach {
                                    return;
                                }
                                if !shooter_is_hive
                                    && b_owner != 0
                                    && players
                                        .get(&b_owner)
                                        .is_some_and(|pl| pl.spawn_protection_left > 0.0)
                                {
                                    return;
                                }
                                let b = &mut buildings[bi];
                                if b.hp == 0 {
                                    return;
                                }
                                let dealt = b.hp.min(u32::from(b_tick_dmg)) as u16;
                                b.hp = b.hp.saturating_sub(u32::from(b_tick_dmg));
                                if let Some(ref mut bs) = building_snap[bi] {
                                    bs.5 = b.hp;
                                }
                                b.last_hit_by = Some(p.owner_id);
                                b.last_hit_src = p.src_tag;
                                if record_metrics && dealt > 0 {
                                    metric_dmg.push((p.owner_id, p.src_tag, dealt));
                                }
                                if b.owner_id == 0 && b.kind == 6 && dealt > 0 {
                                    *attractor_damage
                                        .entry(b.id)
                                        .or_default()
                                        .entry(p.owner_id)
                                        .or_insert(0) += u32::from(dealt);
                                } else if b.owner_id != 0 {
                                    damaged_owners.insert(b.owner_id, p.owner_id);
                                    if b.kind == 0 && dealt > 0 {
                                        if players.get(&b.owner_id).is_some_and(|pl| pl.is_hive) {
                                            *hive_hq_damage
                                                .entry(b.id)
                                                .or_default()
                                                .entry(p.owner_id)
                                                .or_insert(0) += u32::from(dealt);
                                        }
                                        hq_dmg_by_owner.push((
                                            b.owner_id,
                                            u32::from(dealt),
                                            true,
                                        ));
                                    }
                                }
                                if let Some(tl) = tlog.as_mut() {
                                    let sr = owner_rings.get(&p.owner_id).copied().unwrap_or(0);
                                    let dr = Self::ring_for_radius_with(
                                        (bx * bx + by * by).sqrt(),
                                        ring1_r,
                                        ring2_r,
                                    );
                                    tl.log_damage(
                                        p.src_tag,
                                        DST_BUILDING_OFFSET + b.kind,
                                        sr,
                                        dr,
                                        dealt,
                                    );
                                }
                            },
                        );
                    }
                    return p.ttl > 0.0;
                }

                // Strict in-flight physical LoS: projectile always hits the first enemy building on its path
                if let Some((hit_id, hit_idx, hx, hy, _, _)) = raycast_first_enemy_building(
                    prev_x,
                    prev_y,
                    next_x,
                    next_y,
                    p.owner_id,
                    0.0,
                    building_grid,
                    building_snap,
                    |b_owner| {
                        shooter_is_hive
                            || b_owner == 0
                            || !players
                                .get(&b_owner)
                                .is_some_and(|pl| pl.spawn_protection_left > 0.0)
                    },
                ) {
                    if !p.target_is_building || hit_id != p.target_id {
                        p.target_id = hit_id;
                        p.target_idx = hit_idx;
                        p.target_is_building = true;
                        p.target_x = hx;
                        p.target_y = hy;
                        p.ttl = 0.0;
                    }
                }

                if p.ttl > 0.0 {
                    p.x = next_x;
                    p.y = next_y;
                    return true;
                }

                let mut impact_x = p.target_x;
                let mut impact_y = p.target_y;
                let mut direct_hit_unit_idx: Option<usize> = None;

                if p.target_id != 0 {
                    if !p.target_is_building {
                        let resolved = if units
                            .get(p.target_idx)
                            .is_some_and(|u| u.id == p.target_id)
                        {
                            Some(p.target_idx)
                        } else {
                            units.iter().position(|u| u.id == p.target_id)
                        };
                        if let Some(ui) = resolved {
                            let u = &mut units[ui];
                            impact_x = u.x;
                            impact_y = u.y;
                            if u.owner_id != p.owner_id && u.hp > 0 {
                                let attacker_is_hive =
                                    players.get(&p.owner_id).is_some_and(|pl| pl.is_hive);
                                let protected = !attacker_is_hive
                                    && u.owner_id != 0
                                    && players
                                        .get(&u.owner_id)
                                        .is_some_and(|pl| pl.spawn_protection_left > 0.0);
                                if !protected {
                                    let dmg_amt = p.damage;
                                    let dealt = u.hp.min(dmg_amt);
                                    u.hp = u.hp.saturating_sub(dmg_amt);
                                    unit_snap[ui].4 = u.hp;
                                    u.last_hit_by = Some(p.owner_id);
                                    u.last_hit_src = p.src_tag;
                                    if record_metrics && dealt > 0 {
                                        metric_dmg.push((p.owner_id, p.src_tag, dealt));
                                    }
                                    if u.owner_id != 0 {
                                        damaged_owners.insert(u.owner_id, p.owner_id);
                                    }
                                    if let Some(tl) = tlog.as_mut() {
                                        let sr = owner_rings.get(&p.owner_id).copied().unwrap_or(0);
                                        let dr = Self::ring_for_radius_with(
                                            (impact_x * impact_x + impact_y * impact_y).sqrt(),
                                            ring1_r,
                                            ring2_r,
                                        );
                                        tl.log_damage(p.src_tag, u.kind, sr, dr, dealt);
                                    }
                                    direct_hit_unit_idx = Some(ui);
                                }
                            }
                        }
                    } else {
                        let resolved = if buildings
                            .get(p.target_idx)
                            .is_some_and(|b| b.id == p.target_id)
                        {
                            Some(p.target_idx)
                        } else {
                            buildings.iter().position(|b| b.id == p.target_id)
                        };
                        if let Some(bi) = resolved {
                            if let Some((_, _, bx, by, _, _, _)) = building_snap[bi] {
                                impact_x = bx;
                                impact_y = by;
                            }
                            let b = &mut buildings[bi];
                            if b.owner_id != p.owner_id && b.hp > 0 {
                                let attacker_is_hive =
                                    players.get(&p.owner_id).is_some_and(|pl| pl.is_hive);
                                let protected = !attacker_is_hive
                                    && players
                                        .get(&b.owner_id)
                                        .is_some_and(|pl| pl.spawn_protection_left > 0.0);
                                if !protected {
                                    let is_turret_shot = (20..=22).contains(&p.src_tag);
                                    let dmg_amt = if is_turret_shot {
                                        let mult = if p.building_dmg_mult > 0.0 {
                                            p.building_dmg_mult
                                        } else {
                                            turret_b_mult
                                        };
                                        (f32::from(p.damage) * mult).round().max(1.0) as u16
                                    } else {
                                        p.damage
                                    };
                                    let dealt = b.hp.min(u32::from(dmg_amt)) as u16;
                                    b.hp = b.hp.saturating_sub(u32::from(dmg_amt));
                                    if let Some(ref mut bs) = building_snap[bi] {
                                        bs.5 = b.hp;
                                    }
                                    b.last_hit_by = Some(p.owner_id);
                                    b.last_hit_src = p.src_tag;
                                    if record_metrics && dealt > 0 {
                                        metric_dmg.push((p.owner_id, p.src_tag, dealt));
                                    }
                                    if b.owner_id == 0 && b.kind == 6 && dealt > 0 {
                                        *attractor_damage
                                            .entry(b.id)
                                            .or_default()
                                            .entry(p.owner_id)
                                            .or_insert(0) += u32::from(dealt);
                                    } else if b.owner_id != 0 {
                                        damaged_owners.insert(b.owner_id, p.owner_id);
                                        if b.kind == 0 && dealt > 0 {
                                            if players.get(&b.owner_id).is_some_and(|pl| pl.is_hive) {
                                                *hive_hq_damage
                                                    .entry(b.id)
                                                    .or_default()
                                                    .entry(p.owner_id)
                                                    .or_insert(0) += u32::from(dealt);
                                            }
                                            let is_turret = (20..=22).contains(&p.src_tag);
                                            hq_dmg_by_owner.push((
                                                b.owner_id,
                                                u32::from(dealt),
                                                is_turret,
                                            ));
                                        }
                                    }
                                    if let Some(tl) = tlog.as_mut() {
                                        let sr = owner_rings.get(&p.owner_id).copied().unwrap_or(0);
                                        let dr = Self::ring_for_radius_with(
                                            (impact_x * impact_x + impact_y * impact_y).sqrt(),
                                            ring1_r,
                                            ring2_r,
                                        );
                                        tl.log_damage(
                                            p.src_tag,
                                            DST_BUILDING_OFFSET + b.kind,
                                            sr,
                                            dr,
                                            dealt,
                                        );
                                    }
                                }
                            }
                        }
                    }
                }

                if p.splash_radius > 0.0 && p.splash_dmg_ratio > 0.0 {
                    let splash_dmg = (f32::from(p.damage) * p.splash_dmg_ratio).round().max(1.0) as u16;
                    unit_grid.for_each_in_radius(
                        impact_x,
                        impact_y,
                        p.splash_radius,
                        |ui, ux, uy, _d2| {
                            if Some(ui) == direct_hit_unit_idx {
                                return;
                            }
                            let u = &mut units[ui];
                            if u.owner_id == p.owner_id || u.hp == 0 {
                                return;
                            }
                            let attacker_is_hive =
                                players.get(&p.owner_id).is_some_and(|pl| pl.is_hive);
                            if !attacker_is_hive
                                && u.owner_id != 0
                                && players
                                    .get(&u.owner_id)
                                    .is_some_and(|pl| pl.spawn_protection_left > 0.0)
                            {
                                return;
                            }
                            let dealt = u.hp.min(splash_dmg);
                            u.hp = u.hp.saturating_sub(splash_dmg);
                            unit_snap[ui].4 = u.hp;
                            u.last_hit_by = Some(p.owner_id);
                            u.last_hit_src = p.src_tag;
                            if record_metrics && dealt > 0 {
                                metric_dmg.push((p.owner_id, p.src_tag, dealt));
                            }
                            if u.owner_id != 0 {
                                damaged_owners.insert(u.owner_id, p.owner_id);
                            }
                            if let Some(tl) = tlog.as_mut() {
                                let sr = owner_rings.get(&p.owner_id).copied().unwrap_or(0);
                                let dr = Self::ring_for_radius_with(
                                    (ux * ux + uy * uy).sqrt(),
                                    ring1_r,
                                    ring2_r,
                                );
                                tl.log_damage(p.src_tag, u.kind, sr, dr, dealt);
                            }
                        },
                    );
                }

                false
            });
        }

        if record_metrics && !metric_dmg.is_empty() {
            for (attacker, src_tag, dealt) in metric_dmg {
                if let Some(ap) = self.players.get(&attacker) {
                    if ap.is_bot && !ap.is_hive {
                        let p_idx = usize::from(ap.bot_archetype)
                            .min(crate::metrics::NUM_BOT_PROFILES - 1);
                        let s_idx = match src_tag {
                            0 => 0,
                            1 => 1,
                            2 => 2,
                            20 => 3,
                            21 => 4,
                            22 => 5,
                            _ => 1,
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
