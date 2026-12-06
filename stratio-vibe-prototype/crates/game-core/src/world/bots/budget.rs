use crate::config::WorldConfig;
use crate::protocol::ClientMessage;

use super::memory::BotView;
use super::profiles::BotProfile;

#[derive(Debug, Clone, Copy)]
pub(super) struct EnergyBudget {
    pub reserve: f32,
    pub spendable: f32,
    pub escape_tp_cost_est: f32,
    pub starved_for_combat: bool,
}

impl EnergyBudget {
    pub fn compute(view: &BotView, profile: &BotProfile, wcfg: &WorldConfig) -> Self {
        let escape_tp_cost_est = (wcfg.teleport_base_cost
            + (view.combat_level_sum as f32) * wcfg.teleport_module_cost
            + 380.0 * wcfg.teleport_dist_factor)
            .round();

        // Phase 1 (Ring 1, HQ Lv1): intentional energy hunger — keep reserves minimal so bots
        // actively convert energy into early skirmishes (35% combat energy) instead of stalling.
        let (turret_burst_reserve, escape_reserve, cap_frac) = if view.hq_lvl <= 1 {
            let t_res = if view.turrets > 0 && (view.in_combat || view.enemy_threat_power > 0.5) {
                (view.turret_dps_drain * 1.5).min(view.energy_cap * 0.22)
            } else if view.turrets > 0 {
                (view.turret_dps_drain * 0.5).min(view.energy_cap * 0.10)
            } else {
                0.0
            };
            (t_res, 0.0_f32, 0.25_f32)
        } else {
            let t_res = if view.turrets > 0 {
                let sec = if view.in_combat || view.enemy_threat_power > 0.5 {
                    profile.reserve_turret_sec
                } else {
                    profile.reserve_turret_sec * 0.35
                };
                (view.turret_dps_drain * sec).min(view.energy_cap * 0.42)
            } else {
                0.0
            };
            let e_res = if profile.w_escape_tp >= 1.0 {
                (escape_tp_cost_est * 0.80).min(view.energy_cap * 0.40)
            } else {
                0.0
            };
            (t_res, e_res, 0.60_f32)
        };

        let reserve = (turret_burst_reserve + escape_reserve).min(view.energy_cap * cap_frac);
        let spendable = (view.energy - reserve).max(0.0);
        let starved_for_combat =
            view.turrets > 0 && (view.in_combat || view.enemy_threat_power > 1.0) && view.energy < reserve;

        Self {
            reserve,
            spendable,
            escape_tp_cost_est,
            starved_for_combat,
        }
    }

    /// Returns a pause/unpause `ConfigureBuilding` command if a barrack needs toggling to protect turret energy
    /// or cap scout/Lv1-archer count for `TurretDropper`.
    pub fn pick_barrack_pause_cmd(&self, view: &BotView, profile: &BotProfile) -> Option<ClientMessage> {
        if view.barracks == 0 {
            return None;
        }
        let resume_buf = if view.hq_lvl <= 1 { 16.0 } else { 28.0 };
        if profile.scout_barrack_only {
            // On Lv1 allow up to 4 slots (2 Archers) to contest R1 Beacons & scoop orbs; on Lv2+ keep 2-3 scouts.
            let (max_slots, min_slots) = if view.hq_lvl <= 1 { (4, 3) } else { (4, 2) };
            let should_pause = view.own_unit_slots >= max_slots || self.starved_for_combat;
            let should_resume = view.own_unit_slots < min_slots
                && !self.starved_for_combat
                && view.energy >= self.reserve + resume_buf;
            for b in &view.own_buildings {
                if b.kind != 3 {
                    continue;
                }
                let is_paused = (b.meta & 0x01) != 0;
                if should_pause && !is_paused {
                    return Some(ClientMessage::ConfigureBuilding {
                        building_id: b.id,
                        meta: b.meta | 0x01,
                    });
                }
                if should_resume && is_paused {
                    return Some(ClientMessage::ConfigureBuilding {
                        building_id: b.id,
                        meta: b.meta & !0x01,
                    });
                }
            }
            return None;
        }
        // Unpause paused barracks with hysteresis in combat to avoid rapid pause/unpause chatter
        let resume_need = if view.in_combat || view.enemy_threat_power > 0.5 {
            self.reserve + resume_buf * 2.0
        } else {
            self.reserve + resume_buf
        };
        if !self.starved_for_combat && view.energy >= resume_need {
            for b in &view.own_buildings {
                if b.kind == 3 && (b.meta & 0x01) != 0 {
                    return Some(ClientMessage::ConfigureBuilding {
                        building_id: b.id,
                        meta: b.meta & !0x01,
                    });
                }
            }
        }
        if view.turrets > 0 && self.starved_for_combat {
            // Pause one unpaused barrack so turrets never starve during active combat
            for b in &view.own_buildings {
                if b.kind == 3 && (b.meta & 0x01) == 0 {
                    return Some(ClientMessage::ConfigureBuilding {
                        building_id: b.id,
                        meta: b.meta | 0x01,
                    });
                }
            }
        }
        None
    }
}
