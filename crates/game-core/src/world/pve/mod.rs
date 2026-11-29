mod attractors;
mod hives;

use super::World;
use crate::types::CombatHeatSpot;

impl World {
    pub(super) fn step_pve(&mut self, dt: f32) {
        self.step_hives(dt);
        self.step_attractors(dt);

        let now = self.elapsed_sec;
        self.combat_heats.retain(|h| now < h.until_sec);
    }

    pub(super) fn record_combat_heat(&mut self, x: f32, y: f32, weight: f32) {
        let now = self.elapsed_sec;
        let cluster_r = self.config.world.combat_heat_cluster_radius;
        let cluster_r2 = cluster_r * cluster_r;
        let max_power = self.config.world.combat_heat_max_power;
        let max_spots = self.config.world.combat_heat_max_spots;
        let delay_sec = self.config.world.combat_heat_delay_sec;
        let ttl_sec = self.config.world.combat_heat_ttl_sec;
        for h in &mut self.combat_heats {
            let dx = h.x - x;
            let dy = h.y - y;
            if dx * dx + dy * dy <= cluster_r2 {
                h.x = h.x * 0.7 + x * 0.3;
                h.y = h.y * 0.7 + y * 0.3;
                h.power = (h.power + weight).min(max_power);
                h.until_sec = h.until_sec.max(now + ttl_sec);
                return;
            }
        }
        if self.combat_heats.len() < max_spots {
            self.combat_heats.push(CombatHeatSpot {
                x,
                y,
                power: weight,
                show_at_sec: now + delay_sec,
                until_sec: now + ttl_sec,
            });
        }
    }
}
