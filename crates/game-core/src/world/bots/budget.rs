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
        let turret_burst_reserve = if view.turrets > 0 {
            let sec = if view.in_combat || view.enemy_threat_power > 0.5 {
                profile.reserve_turret_sec
            } else {
                profile.reserve_turret_sec * 0.45
            };
            (view.turret_dps_drain * sec).min(view.energy_cap * 0.45)
        } else {
            0.0
        };

        let fire_mult = if view.under_fire {
            wcfg.teleport_under_fire_mult.max(1.0)
        } else {
            1.0
        };
        let escape_tp_cost_est = ((wcfg.teleport_base_cost
            + (view.combat_level_sum as f32) * wcfg.teleport_module_cost
            + 380.0 * wcfg.teleport_dist_factor)
            * fire_mult)
            .round();
        let escape_reserve = if profile.w_escape_tp >= 1.0 && view.hq_lvl >= 2 {
            (escape_tp_cost_est * 0.85).min(view.energy_cap * 0.45)
        } else {
            0.0
        };

        let reserve = (turret_burst_reserve + escape_reserve).min(view.energy_cap * 0.65);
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
    /// or cap scout Raiders for `TurretDropper`.
    pub fn pick_barrack_pause_cmd(&self, view: &BotView, profile: &BotProfile) -> Option<ClientMessage> {
        if view.barracks == 0 {
            return None;
        }
        if profile.scout_barrack_only {
            let should_pause =
                view.own_units_count >= 3 || self.starved_for_combat || view.energy < self.reserve;
            let should_resume = view.own_units_count < 2
                && !self.starved_for_combat
                && view.energy >= self.reserve + 20.0;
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
        if view.turrets == 0 {
            return None;
        }
        if self.starved_for_combat {
            // Pause one unpaused barrack so turrets never starve
            for b in &view.own_buildings {
                if b.kind == 3 && (b.meta & 0x01) == 0 {
                    return Some(ClientMessage::ConfigureBuilding {
                        building_id: b.id,
                        meta: b.meta | 0x01,
                    });
                }
            }
        } else if view.energy >= self.reserve + 40.0 {
            // Unpause one paused barrack once energy recovered
            for b in &view.own_buildings {
                if b.kind == 3 && (b.meta & 0x01) != 0 {
                    return Some(ClientMessage::ConfigureBuilding {
                        building_id: b.id,
                        meta: b.meta & !0x01,
                    });
                }
            }
        }
        None
    }
}
