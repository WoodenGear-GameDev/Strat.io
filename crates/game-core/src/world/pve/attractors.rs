use std::f32::consts::TAU;

use rand::Rng;

use crate::telemetry::SRC_UNKNOWN;
use crate::types::{Building, PendingAttractor};

use super::super::World;

pub const ATTRACTOR_KIND: u8 = 6;

impl World {
    pub(super) fn step_attractors(&mut self, dt: f32) {
        // 1. Tick active telegraph countdowns and materialize ready Beacons
        if !self.pending_attractors.is_empty() {
            let mut ready: Vec<PendingAttractor> = Vec::new();
            self.pending_attractors.retain_mut(|pa| {
                pa.remaining_sec -= dt;
                if pa.remaining_sec <= 0.0 {
                    ready.push(*pa);
                    false
                } else {
                    true
                }
            });
            for pa in ready {
                self.materialize_attractor(pa);
            }
        }

        let max_active = self.config.pve.attractor_max_active;
        if max_active == 0 {
            return;
        }
        let active_count = self
            .buildings
            .iter()
            .filter(|b| b.owner_id == 0 && b.kind == ATTRACTOR_KIND && b.hp > 0)
            .count();
        if active_count + self.pending_attractors.len() >= max_active {
            return;
        }

        self.attractor_spawn_accum -= dt;
        if self.attractor_spawn_accum > 0.0 {
            return;
        }

        self.spawn_attractor();
        self.attractor_spawn_accum = self.config.pve.attractor_spawn_interval_sec.max(10.0);
    }

    pub(in super::super) fn materialize_attractor(&mut self, pa: PendingAttractor) {
        self.attractor_activated_at.insert(pa.id, self.elapsed_sec);
        self.buildings.push(Building {
            id: pa.id,
            owner_id: 0,
            kind: ATTRACTOR_KIND,
            level: pa.ring,
            meta: 0,
            rel_x: pa.x,
            rel_y: pa.y,
            hp: pa.max_hp,
            max_hp: pa.max_hp,
            angle: 0,
            cooldown_left: 0.0,
            invested_cost: 0.0,
            invested_trophies: 0.0,
            last_hit_by: None,
            last_hit_src: SRC_UNKNOWN,
            ruin_left: 0.0,
            repair_left_sec: 0.0,
            repair_total_sec: 0.0,
            repair_hp_left: 0,
            repair_hp_accum: 0.0,
            reconfig_left_sec: 0.0,
            last_mode_switch_sec: -100.0,
            last_fire_target_owner: 0,
            last_fire_elapsed: -100.0,
        });
    }

    fn pick_attractor_ring(&mut self) -> u8 {
        let ring1_r = self.config.world.ring1_radius;
        let ring2_r = self.config.world.ring2_radius;

        let mut has_attr = [false; 3];
        for b in &self.buildings {
            if b.owner_id == 0 && b.kind == ATTRACTOR_KIND && b.hp > 0 {
                let r = Self::ring_for_radius_with(b.rel_x.hypot(b.rel_y), ring1_r, ring2_r);
                has_attr[usize::from(r.clamp(1, 3) - 1)] = true;
            }
        }
        for pa in &self.pending_attractors {
            has_attr[usize::from(pa.ring.clamp(1, 3) - 1)] = true;
        }

        let mut players_in_ring = [0_u32; 3];
        for (&pid, z) in &self.zones {
            if self.players.get(&pid).is_some_and(|p| !p.is_hive) {
                let r = Self::ring_for_radius_with(z.x.hypot(z.y), ring1_r, ring2_r);
                players_in_ring[usize::from(r.clamp(1, 3) - 1)] += 1;
            }
        }

        // Prefer occupied rings that do not already have a Beacon, weighted by player presence
        let mut weights = [0_u32; 3];
        for i in 0..3 {
            if players_in_ring[i] > 0 && !has_attr[i] {
                weights[i] = players_in_ring[i];
            }
        }
        if weights.iter().sum::<u32>() == 0 {
            weights = players_in_ring;
        }
        if weights.iter().sum::<u32>() == 0 {
            for i in 0..3 {
                weights[i] = if !has_attr[i] { 1 } else { 0 };
            }
        }
        if weights.iter().sum::<u32>() == 0 {
            weights = [1, 1, 1];
        }

        let total: u32 = weights.iter().sum();
        let mut roll = self.rng.gen_range(0..total);
        for (i, &w) in weights.iter().enumerate() {
            if roll < w {
                return (i as u8) + 1;
            }
            roll -= w;
        }
        2
    }

    fn spawn_attractor(&mut self) {
        let ring1_r = self.config.world.ring1_radius;
        let ring2_r = self.config.world.ring2_radius;
        let map_r = self.config.world.map_radius;
        let ring = self.pick_attractor_ring();
        let (min_r, max_r) = match ring {
            1 => (280.0_f32, (ring1_r - 180.0).max(340.0)),
            2 => (ring1_r + 180.0, (ring2_r - 180.0).max(ring1_r + 240.0)),
            _ => (ring2_r + 180.0, (map_r - 260.0).max(ring2_r + 240.0)),
        };
        let attr_r = self.config.pve.attractor_radius.max(20.0);

        let (mut sx, mut sy) = ((min_r + max_r) * 0.5, 0.0_f32);
        let mut best_clearance = f32::NEG_INFINITY;
        for _ in 0..24 {
            let angle = self.rng.gen_range(0.0..TAU);
            let dist = self.rng.gen_range(min_r..=max_r);
            let cx = angle.cos() * dist;
            let cy = angle.sin() * dist;
            let mut min_clear = f32::MAX;
            for z in self.zones.values() {
                let clear = (cx - z.x).hypot(cy - z.y) - (attr_r + z.radius);
                if clear < min_clear {
                    min_clear = clear;
                }
            }
            for b in &self.buildings {
                if b.owner_id == 0 && b.kind == ATTRACTOR_KIND && b.hp > 0 {
                    let clear = (cx - b.rel_x).hypot(cy - b.rel_y) - attr_r * 4.0;
                    if clear < min_clear {
                        min_clear = clear;
                    }
                }
            }
            for pa in &self.pending_attractors {
                let clear = (cx - pa.x).hypot(cy - pa.y) - attr_r * 4.0;
                if clear < min_clear {
                    min_clear = clear;
                }
            }
            if min_clear > best_clearance {
                best_clearance = min_clear;
                sx = cx;
                sy = cy;
                if best_clearance >= 300.0 {
                    break;
                }
            }
        }

        let r_idx = usize::from(ring.clamp(1, 3) - 1);
        let hp = self.config.pve.attractor_hp_by_ring[r_idx].max(200);
        let telegraph_sec = self.config.pve.attractor_telegraph_sec.max(0.0);
        let id = self.alloc_entity_id();
        let pa = PendingAttractor {
            id,
            x: sx,
            y: sy,
            ring,
            max_hp: hp,
            radius: attr_r,
            remaining_sec: telegraph_sec,
            total_sec: telegraph_sec,
        };
        if telegraph_sec > 0.0 {
            self.pending_attractors.push(pa);
        } else {
            self.materialize_attractor(pa);
        }
    }
}
