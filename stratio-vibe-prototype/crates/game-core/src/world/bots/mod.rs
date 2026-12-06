mod brain;
mod budget;
mod layout;
mod memory;
mod profiles;

use rand::Rng;

use crate::types::PlayerId;

use super::World;
use profiles::bot_profile;

impl World {
    /// Deterministic, human-APM bot AI loop (5-10 ticks per cycle, max 2 ClientMessages per cycle).
    pub(super) fn step_bots(&mut self, dt: f32) {
        self.bot_maintain_roster();

        let mut bot_ids: Vec<(PlayerId, u8)> = self
            .players
            .values()
            .filter(|p| p.is_bot && !p.is_hive)
            .map(|p| (p.id, p.bot_archetype))
            .collect();
        bot_ids.sort_unstable_by_key(|&(pid, _)| pid);

        let mut ready_bots: Vec<(PlayerId, u8)> = Vec::new();
        for (pid, arch) in bot_ids {
            if let Some(p) = self.players.get_mut(&pid) {
                p.bot_think_cooldown -= dt;
                if p.bot_think_cooldown <= 0.0 {
                    // Human APM cadence: 10..16 ticks (0.50..0.80s at 20 TPS) +/- 1.5 tick jitter
                    let base_ticks: f32 = self.rng.gen_range(11.0..=15.0);
                    let jitter_ticks: f32 = self.rng.gen_range(-1.5..=1.5);
                    let tick_sec = 1.0 / f32::from(self.config.world.tick_rate.max(1));
                    p.bot_think_cooldown = ((base_ticks + jitter_ticks).max(10.0)) * tick_sec;
                    ready_bots.push((pid, arch));
                }
            }
        }
        if ready_bots.is_empty() {
            return;
        }

        // Global Top-3 leaderboard (same visibility rule as snapshot.rs)
        let min_score = self.config.world.minimap_leader_min_score;
        let mut ranked: Vec<(PlayerId, u32)> = self
            .players
            .values()
            .filter(|p| !p.is_hive && (p.score >= min_score || p.hq_level >= 3))
            .map(|p| (p.id, p.score))
            .collect();
        ranked.sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let top3_ids: Vec<PlayerId> = ranked.into_iter().take(3).map(|(id, _)| id).collect();

        for (pid, arch) in ready_bots {
            let (mut memory, mut mission, mut scout_ang) = self
                .players
                .get_mut(&pid)
                .map(|p| {
                    (
                        std::mem::take(&mut p.bot_known_intel),
                        p.bot_mission,
                        p.bot_scout_angle,
                    )
                })
                .unwrap_or_default();

            let Some(view) = self.build_bot_view_and_update_memory(pid, &top3_ids, &mut memory)
            else {
                if let Some(p) = self.players.get_mut(&pid) {
                    p.bot_known_intel = memory;
                }
                continue;
            };

            let profile = bot_profile(arch);
            self.bot_run_three_contour_brain(
                pid,
                &profile,
                &view,
                &memory,
                &mut mission,
                &mut scout_ang,
            );

            if let Some(p) = self.players.get_mut(&pid) {
                p.bot_known_intel = memory;
                p.bot_mission = mission;
                p.bot_scout_angle = scout_ang;
            }
        }
    }
}
