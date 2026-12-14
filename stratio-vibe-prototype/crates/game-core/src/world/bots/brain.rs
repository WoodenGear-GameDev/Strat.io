use std::collections::HashMap;
use std::f32::consts::TAU;

use rand::Rng;

use crate::protocol::ClientMessage;
use crate::types::{BotKnownTarget, EntityId, PlayerId, SquadMission, SquadMissionState};

use super::super::World;
use super::budget::EnergyBudget;
use super::memory::BotView;
use super::profiles::BotProfile;

enum BotAction {
    Cmd(ClientMessage),
    OffensiveTp(f32, f32),
    EscapeTp(f32, f32),
}

#[derive(Debug, Clone, Copy)]
struct MissionProposal {
    mission: SquadMission,
    utility: f32,
    target_player_id: PlayerId,
    target_attractor_id: EntityId,
    target_pos: (f32, f32),
    focus_building_id: EntityId,
    want_reinforce: bool,
    commit_ticks: u64,
    recall_home: bool,
}

impl World {
    /// 3-contour deterministic bot AI with strict human APM parity (max 2 ClientMessages per cycle):
    /// - Slot 1: `BaseController` (StagePolicy build/upgrade, PointRepair, EscapeTP, BaseFocus/Orbs, BaseDrop)
    /// - Slot 2: `SquadMissionController` (persistent mission state machine with hysteresis & anti-spam)
    /// If one contour doesn't need a command this cycle, the other may use both slots (total <= 2).
    pub(super) fn bot_run_three_contour_brain(
        &mut self,
        pid: PlayerId,
        profile: &BotProfile,
        view: &BotView,
        memory: &HashMap<PlayerId, BotKnownTarget>,
        mission: &mut SquadMissionState,
        scout_ang: &mut f32,
    ) {
        self.update_mission_sensors(view, mission);
        let budget = EnergyBudget::compute(view, profile, &self.config.world);

        // Human-like situational camera focus + lazy second-contour planning:
        // - Executes at most 1 command per cycle and only plans the second contour if the first is idle
        //   (prevents dropped squad orders from mutating anti-spam state).
        // - Urgent EscapeTP ready to fire -> base focus immediately.
        // - Base taking serious damage with squad still out -> squad focus first (instant DefendHome),
        //   then immediately switch focus to base (repair, turrets, retreat).
        // - Otherwise keep focus on current contour for up to 3 consecutive actions until idle.
        let urgent_base =
            (mission.pending_tp_kind == 2 || mission.pending_tp_kind == 1)
                && view.tick >= mission.pending_tp_fire_tick;
        let ch = profile.ch;
        let dps_thr = (4.0 - 2.0 * ch.preservation + 1.0 * ch.aggression).clamp(2.0, 5.0);
        let threat_mult = (0.85 - 0.35 * ch.preservation + 0.25 * ch.aggression).clamp(0.45, 1.05);
        // V2: Never re-trigger urgent_recall if already in DefendHome or just commanded squad
        let urgent_recall = !urgent_base
            && !view.live_squads.is_empty()
            && mission.mission != SquadMission::DefendHome
            && view.tick.saturating_sub(mission.last_cmd_tick) >= 12
            && (mission.recent_dps_pct_per_sec >= dps_thr
                || (view.enemy_non_hive_threat_power >= 2.0
                    && view.enemy_non_hive_threat_power > view.own_turret_power * threat_mult));

        // U3: Human camera-pan delay between base and squad (bypassed by emergency hotkeys)
        if !urgent_base && !urgent_recall && view.tick < mission.camera_ready_tick {
            return;
        }

        let try_base_first = if urgent_base {
            true
        } else if urgent_recall {
            false
        } else {
            mission.focus_is_base
        };

        let has_drones = !view.live_squads.is_empty() || view.garrison_count > 0;

        if try_base_first {
            let base_actions =
                self.plan_base_controller(pid, profile, view, &budget, memory, mission);
            for act in &base_actions {
                if self.exec_bot_action(pid, view, act) {
                    match act {
                        BotAction::Cmd(cmd) => {
                            if let Some(tool) = Self::build_tool_id(cmd) {
                                mission.last_build_tick = view.tick;
                                mission.last_build_tool = tool;
                            }
                        }
                        BotAction::EscapeTp(_, _) => {
                            // V1: Set EscapeTP cooldown only after server accepts teleport
                            mission.next_escape_tp_tick =
                                view.tick + self.rng.gen_range(360..=500);
                        }
                        BotAction::OffensiveTp(_, _) => {
                            // V1: Set OffensiveTP cooldown only after server accepts teleport
                            mission.next_offensive_tp_tick =
                                view.tick + self.rng.gen_range(400..=600);
                        }
                    }
                    mission.focus_streak = mission.focus_streak.saturating_add(1);
                    if mission.focus_streak >= 3 && has_drones {
                        mission.focus_is_base = false;
                        mission.focus_streak = 0;
                        mission.camera_ready_tick = view.tick + self.rng.gen_range(10..=16);
                    }
                    return;
                }
            }
            if has_drones {
                mission.focus_is_base = false;
                mission.focus_streak = 0;
                mission.camera_ready_tick = view.tick + self.rng.gen_range(10..=16);
            }
        } else {
            let squad_actions =
                self.plan_squad_mission_controller(profile, view, memory, mission, scout_ang);
            for act in &squad_actions {
                if self.exec_bot_action(pid, view, act) {
                    if urgent_recall {
                        // V2: Quick emergency glance back to base after DefendHome hotkey
                        mission.focus_is_base = true;
                        mission.focus_streak = 0;
                        mission.camera_ready_tick = view.tick + self.rng.gen_range(4..=6);
                    } else {
                        mission.focus_streak = mission.focus_streak.saturating_add(1);
                        if mission.focus_streak >= 3 {
                            mission.focus_is_base = true;
                            mission.focus_streak = 0;
                            mission.camera_ready_tick = view.tick + self.rng.gen_range(24..=32);
                        }
                    }
                    return;
                }
            }
            mission.focus_is_base = true;
            mission.focus_streak = 0;
            if has_drones && !urgent_recall {
                mission.camera_ready_tick = view.tick + self.rng.gen_range(24..=32);
            }
        }
    }

    fn build_tool_id(cmd: &ClientMessage) -> Option<u8> {
        match cmd {
            ClientMessage::Build { building_kind, .. } => Some(*building_kind + 1),
            ClientMessage::UpgradeBuilding { .. } => Some(10),
            _ => None,
        }
    }

    fn exec_bot_action(&mut self, pid: PlayerId, view: &BotView, action: &BotAction) -> bool {
        match action {
            BotAction::Cmd(msg) => self.apply_command(pid, msg.clone()).is_none(),
            BotAction::OffensiveTp(tx, ty) => {
                let ok = self
                    .apply_command(
                        pid,
                        ClientMessage::TeleportZone {
                            target_x: *tx,
                            target_y: *ty,
                        },
                    )
                    .is_none();
                if ok && self.metrics_enabled {
                    self.metrics.tp_attack_count += 1;
                }
                ok
            }
            BotAction::EscapeTp(tx, ty) => {
                let ok = self
                    .apply_command(
                        pid,
                        ClientMessage::TeleportZone {
                            target_x: *tx,
                            target_y: *ty,
                        },
                    )
                    .is_none();
                if ok {
                    if self.metrics_enabled {
                        self.metrics.tp_escape_count += 1;
                        if view.hq_lvl >= 3 {
                            self.metrics.tp_escape_lv3_attempts += 1;
                        }
                    }
                    self.tick_events
                        .bot_escape_teleports
                        .push((pid, view.hq_lvl >= 3));
                }
                ok
            }
        }
    }

    fn update_mission_sensors(&self, view: &BotView, mission: &mut SquadMissionState) {
        // 1. Measure real base damage rate (% of total base HP lost per second)
        if mission.prev_hp_tick > 0 && view.tick > mission.prev_hp_tick {
            let dt = (view.tick - mission.prev_hp_tick) as f32 / (view.tick_rate.max(1) as f32);
            if dt > 0.05 {
                let lost = mission.prev_total_hp.saturating_sub(view.own_total_hp);
                let pct_lost = (lost as f32 / view.own_total_max_hp.max(1) as f32) * 100.0;
                let inst_dps = pct_lost / dt;
                mission.recent_dps_pct_per_sec =
                    mission.recent_dps_pct_per_sec * 0.45 + inst_dps * 0.55;
            }
        } else {
            mission.recent_dps_pct_per_sec = 0.0;
        }
        mission.prev_total_hp = view.own_total_hp;
        mission.prev_hp_tick = view.tick;
    }

    // =========================================================================
    // CONTOUR 1 & 3: BaseController (StagePolicy, Budget, Repair, EscapeTP, BaseMove/Orbs, BaseDrop)
    // =========================================================================

    fn plan_base_controller(
        &mut self,
        pid: PlayerId,
        profile: &BotProfile,
        view: &BotView,
        budget: &EnergyBudget,
        memory: &HashMap<PlayerId, BotKnownTarget>,
        mission: &mut SquadMissionState,
    ) -> Vec<BotAction> {
        let mut actions: Vec<BotAction> = Vec::with_capacity(4);
        if view.pending_teleport {
            mission.pending_tp_kind = 0;
        }

        // 1. Emergency DefensiveEscapeTP with human-like aiming delay (0.9-1.5s), scatter, and 18-25s cooldown
        if !view.pending_teleport {
            if mission.pending_tp_kind == 2 {
                if view.tick >= mission.pending_tp_fire_tick {
                    let (tx, ty) = mission.pending_tp_pos;
                    mission.pending_tp_kind = 0;
                    if self.is_escape_tp_spot_valid(pid, view, tx, ty) {
                        actions.push(BotAction::EscapeTp(tx, ty));
                    } else if let Some((ntx, nty)) =
                        self.eval_escape_tp(pid, view, profile, budget, memory, mission)
                    {
                        // Spot became invalid while aiming: quickly re-aim to a fresh valid escape spot
                        mission.pending_tp_kind = 2;
                        mission.pending_tp_target_id = 0;
                        mission.pending_tp_pos = (ntx, nty);
                        mission.pending_tp_fire_tick = view.tick + self.rng.gen_range(8..=12);
                    }
                }
                return actions;
            }
            if view.tick >= mission.next_escape_tp_tick {
                if let Some((tx, ty)) = self.eval_escape_tp(pid, view, profile, budget, memory, mission) {
                    let hq_ratio = (view.hq_hp as f32) / (view.hq_max_hp.max(1) as f32);
                    let delay = if hq_ratio < 0.35 {
                        self.rng.gen_range(16..=24)
                    } else {
                        self.rng.gen_range(18..=30)
                    };
                    mission.pending_tp_kind = 2;
                    mission.pending_tp_target_id = 0;
                    mission.pending_tp_pos = (tx, ty);
                    mission.pending_tp_fire_tick = view.tick + delay;
                    return actions; // Reserve energy during human aiming preparation
                }
            }
        }

        // 1b. V1 + V12: Active OffensiveBaseDrop aiming/fire phase runs right after EscapeTP
        // so it reserves energy and is never silently dropped by lower-priority base actions.
        if !view.pending_teleport && profile.w_base_drop > 0.05 && mission.pending_tp_kind == 1 {
            let (base_ready, eff_tpwr) = Self::is_base_combat_ready(view, profile);
            let under_heavy_fire = !base_ready
                || mission.recent_dps_pct_per_sec >= 4.0
                || view.enemy_non_hive_threat_power > eff_tpwr * 0.85;
            let tid = mission.pending_tp_target_id;
            let (old_ex, old_ey) = mission.pending_tp_enemy_pos;
            let target_ok = if tid == 0 {
                true
            } else if let Some(&(_, ex, ey, _, is_hive, shield_sec)) =
                view.visible_zones.iter().find(|&&(z, _, _, _, _, _)| z == tid)
            {
                !is_hive && shield_sec <= 0.0 && (ex - old_ex).hypot(ey - old_ey) <= 180.0
            } else if let Some(kt) = memory.get(&tid) {
                !kt.is_hive
                    && view.target_shield_sec(tid, memory) <= 0.0
                    && (kt.x - old_ex).hypot(kt.y - old_ey) <= 180.0
            } else {
                false
            };
            let (tx, ty) = mission.pending_tp_pos;
            let spot_ok = self.is_offensive_drop_spot_affordable(pid, view, budget, tx, ty);
            if under_heavy_fire || !target_ok || !spot_ok {
                mission.pending_tp_kind = 0;
            } else if view.tick >= mission.pending_tp_fire_tick {
                mission.pending_tp_kind = 0;
                actions.push(BotAction::OffensiveTp(tx, ty));
                return actions;
            } else {
                return actions; // Reserve energy while aiming offensive TP
            }
        }

        // 2. Barrack pause/unpause (critical energy protection)
        if let Some(pause_cmd) = budget.pick_barrack_pause_cmd(view, profile) {
            actions.push(BotAction::Cmd(pause_cmd));
        }

        // 3. StagePolicy build / upgrade with human UI tool-switch cadence (U3):
        //    same tool (brush/repeat click) = 0.45s (9 ticks), switching tool in UI = 1.0-1.4s (20-28 ticks).
        if let Some(cmd) = self.eval_stage_policy_build_or_upgrade(pid, view, profile, budget) {
            let tool = Self::build_tool_id(&cmd).unwrap_or(0);
            let elapsed = view.tick.saturating_sub(mission.last_build_tick);
            let min_ticks = if mission.last_build_tool == 0 || tool == mission.last_build_tool {
                9
            } else {
                self.rng.gen_range(20..=28)
            };
            if elapsed >= min_ticks {
                actions.push(BotAction::Cmd(cmd));
            }
        }

        // 4. PointRepair (gradual max_hp/10s awareness: never burn energy on doomed normal modules under focus)
        if let Some(cmd) = self.eval_point_repair(view, profile, budget, mission) {
            actions.push(BotAction::Cmd(cmd));
        }

        // 5. BaseFocus, Titan kiting, Beacon cruise, unshielded pursuit
        if let Some(cmd) = self.eval_base_focus_and_move(view, profile, memory, mission) {
            actions.push(BotAction::Cmd(cmd));
        }

        // 6. V12: Non-urgent barrack unit-type adapt (every 5-8s) & turret mode config run AFTER repair/move
        if view.tick >= mission.next_barrack_adapt_tick {
            mission.next_barrack_adapt_tick = view.tick + self.rng.gen_range(100..=160);
            if let Some(cfg_cmd) = Self::pick_barrack_unit_config_cmd(view, profile) {
                actions.push(BotAction::Cmd(cfg_cmd));
            } else if let Some(t_cmd) = Self::pick_turret_mode_cmd(view, profile) {
                actions.push(BotAction::Cmd(t_cmd));
            }
        } else if let Some(t_cmd) = Self::pick_turret_mode_cmd(view, profile) {
            actions.push(BotAction::Cmd(t_cmd));
        }

        // 7. Plan new OffensiveBaseDrop (uses unified is_base_combat_ready from U2/V12)
        if !view.pending_teleport
            && profile.w_base_drop > 0.05
            && mission.pending_tp_kind == 0
            && view.tick >= mission.next_offensive_tp_tick
        {
            let (base_ready, _) = Self::is_base_combat_ready(view, profile);
            if base_ready && mission.recent_dps_pct_per_sec < 3.5 {
                let squad_dist = view
                    .live_squads
                    .first()
                    .map(|&(_, _, sx, sy)| (sx - view.own_zone.x).hypot(sy - view.own_zone.y))
                    .unwrap_or(0.0);
                let busy_with_distant_fight = profile.turret_share < 0.80
                    && matches!(
                        mission.mission,
                        SquadMission::SiegeBase | SquadMission::RaidHive | SquadMission::ContestBeacon
                    )
                    && !view.live_squads.is_empty()
                    && squad_dist > 380.0;
                if !busy_with_distant_fight {
                    if let Some((tid, enemy_pos, drop_pos)) =
                        self.plan_offensive_base_drop(pid, view, profile, budget, memory)
                    {
                        mission.pending_tp_kind = 1;
                        mission.pending_tp_target_id = tid;
                        mission.pending_tp_enemy_pos = enemy_pos;
                        mission.pending_tp_pos = drop_pos;
                        mission.pending_tp_fire_tick = view.tick + self.rng.gen_range(24..=40);
                    }
                }
            }
        } else if mission.pending_tp_kind == 1 {
            mission.pending_tp_kind = 0;
        }

        actions
    }

    fn pick_turret_mode_cmd(view: &BotView, profile: &BotProfile) -> Option<ClientMessage> {
        let turrets: Vec<&super::memory::OwnBuildingInfo> = view
            .own_buildings
            .iter()
            .filter(|b| b.kind == 2 && b.level >= 2)
            .collect();
        if turrets.is_empty() {
            return None;
        }
        let mut vis_raiders = 0u32;
        let mut vis_archers = 0u32;
        let mut vis_titans = 0u32;
        for u in &view.visible_enemy_units {
            match u.kind {
                0 => vis_raiders += 1,
                1 => vis_archers += 1,
                2 => vis_titans += 1,
                _ => {}
            }
        }
        let mut counts = [0usize; 3];
        for b in &turrets {
            let m = usize::from(b.meta & 0x03).min(2);
            counts[m] += 1;
        }
        let total = turrets.len();
        let mut sorted = turrets;
        // Sort outer turrets first so Siege goes to the perimeter/front
        sorted.sort_by(|a, b| {
            let da = a.rel_x * a.rel_x + a.rel_y * a.rel_y;
            let db = b.rel_x * b.rel_x + b.rel_y * b.rel_y;
            db.partial_cmp(&da).unwrap_or(std::cmp::Ordering::Equal)
        });

        let vis_swarm = vis_raiders + vis_archers;
        let low_energy = view.energy < view.energy_cap * 0.20
            && view.energy_income < (view.turret_dps_drain * 0.50 + view.barrack_energy_drain * 0.35);
        let now_sec = view.tick as f32 / (view.tick_rate.max(1) as f32);
        for b in sorted {
            if b.reconfig_left_sec > 0.0 || (now_sec - b.last_mode_switch_sec) < 18.0 {
                continue;
            }
            if view.in_combat && b.hp < b.max_hp {
                continue;
            }
            let cur_mode = b.meta & 0x03;
            let desired = if b.level == 2 {
                // Lv2 (T4): Autocannon vs Plasma ball-lightning scaled by visible swarm size
                let plasma_target = if vis_swarm >= 8 {
                    total.div_ceil(2)
                } else if vis_swarm >= 4 {
                    (total * 35 + 50) / 100
                } else {
                    (total * 20 + 50) / 100
                };
                if counts[1] < plasma_target && !low_energy {
                    1
                } else if counts[1] > plasma_target {
                    0
                } else {
                    cur_mode
                }
            } else {
                // Lv3 (T4): Siege for bases/Titans, Plasma for swarms, Autocannon as cheap reliable core
                let (siege_target, plasma_target) = if profile.turret_share >= 0.80 {
                    // Heavy turret cruisers: ~50-55% Siege, ~20-30% Plasma if swarms visible, rest Auto
                    let s = ((total * 50 + 50) / 100).max(1);
                    let rem = total.saturating_sub(s);
                    let p = if vis_swarm >= 8 {
                        rem.div_ceil(2)
                    } else if vis_swarm >= 4 {
                        (rem * 35 + 50) / 100
                    } else {
                        (rem * 20 + 50) / 100
                    };
                    (s, p)
                } else {
                    // Balanced profiles: Siege ~30-45% (Titans/bases), Plasma ~20-45% (swarms), rest Auto
                    let s = if vis_titans > 0 {
                        ((total * 45 + 50) / 100).max(1)
                    } else {
                        ((total * 30 + 50) / 100).max(1)
                    };
                    let p_pct = if vis_swarm >= 8 {
                        45
                    } else if vis_swarm >= 4 {
                        30
                    } else {
                        20
                    };
                    let p = ((total * p_pct + 50) / 100).min(total.saturating_sub(s));
                    (s, p)
                };
                // V5: Never steal an active Siege turret to build Plasma (or vice versa) when Autocannons exist
                if low_energy && cur_mode != 0 {
                    0
                } else if counts[2] < siege_target
                    && !low_energy
                    && (cur_mode == 0 || (cur_mode == 1 && counts[1] > plasma_target))
                {
                    2
                } else if counts[1] < plasma_target
                    && !low_energy
                    && (cur_mode == 0 || (cur_mode == 2 && counts[2] > siege_target))
                {
                    1
                } else if counts[2] > siege_target && cur_mode == 2 {
                    if counts[1] < plasma_target && !low_energy { 1 } else { 0 }
                } else if counts[1] > plasma_target && cur_mode == 1 {
                    0
                } else {
                    cur_mode
                }
            };

            if desired != cur_mode && desired < b.level {
                return Some(ClientMessage::ConfigureBuilding {
                    building_id: b.id,
                    meta: desired,
                });
            }
        }
        None
    }

    fn eval_stage_policy_build_or_upgrade(
        &mut self,
        pid: PlayerId,
        view: &BotView,
        profile: &BotProfile,
        budget: &EnergyBudget,
    ) -> Option<ClientMessage> {
        let ch = profile.ch;

        // 1. HQ Upgrade gated by `tech_rush`: low tech_rush builds a combat core before jumping rings.
        let min_buildings_for_hq = if view.hq_lvl <= 1 {
            (6.0 - 4.0 * ch.tech_rush).round().clamp(2.0, 6.0) as usize
        } else {
            (10.0 - 6.0 * ch.tech_rush).round().clamp(4.0, 10.0) as usize
        };
        let next_hq_t_cost = if view.hq_lvl < 3 {
            self.building_upgrade_cost(0, view.hq_lvl)
                .map(|(_, t)| t)
                .unwrap_or(0.0)
        } else {
            0.0
        };
        if view.hq_id != 0 && view.hq_lvl < 3 && view.own_buildings.len() >= min_buildings_for_hq {
            if let Some((e_cost, t_cost)) = self.building_upgrade_cost(0, view.hq_lvl) {
                if view.energy >= e_cost && view.trophies >= t_cost {
                    return Some(ClientMessage::UpgradeBuilding {
                        building_id: view.hq_id,
                    });
                }
            }
        }
        let saving_for_hq = next_hq_t_cost > 0.0
            && ch.tech_rush >= 0.65
            && view.trophies >= next_hq_t_cost * 0.55;

        let _ = self.ensure_base_grid(pid);
        let (free_hexes, free_rhombuses) = self
            .base_grid_cache
            .get(&pid)
            .map(|c| (c.free_hexes.len(), c.free_rhombuses.len()))
            .unwrap_or((0, 0));

        let avail_e = if (view.hq_lvl <= 1 || view.own_buildings.len() < 7) && !view.in_combat {
            view.energy
        } else {
            budget.spendable
        };

        let lv1_gen_limit = self.config.pve.hive_greedy_lv1_gen_limit.max(3);
        let has_lv2_barrack = view.own_buildings.iter().any(|b| b.kind == 3 && b.level >= 2);
        let has_lv3_barrack = view.own_buildings.iter().any(|b| b.kind == 3 && b.level >= 3);
        let max_allowed = view.hq_lvl.saturating_add(1).min(3);
        let under_upgraded_combat = view
            .own_buildings
            .iter()
            .filter(|b| (b.kind == 2 || b.kind == 3) && b.level < max_allowed)
            .count();
        let combat_total = view.turrets + view.barracks;

        // Real energy balance: realistic duty cycle for turrets (40%) and barracks (32%, idle at unit_cap)
        let energy_demand = (view.turret_dps_drain * 0.40 + view.barrack_energy_drain * 0.32).max(5.0);
        let target_income = energy_demand * ch.eco_target_ratio();
        let tank_nearly_full = view.energy >= view.energy_cap * 0.80 && !view.in_combat;

        // Early Archer unlock (Barrack Lv2 on HQ Lv1)
        if !has_lv2_barrack && view.barracks >= 1 && view.gens >= lv1_gen_limit.min(3) {
            let ready_for_archer_upg = profile.turret_share < 0.80 || view.turrets >= 1;
            if ready_for_archer_upg {
                if let Some(b) = view.own_buildings.iter().find(|b| b.kind == 3 && b.level == 1) {
                    if let Some((e_cost, t_cost)) = self.building_upgrade_cost(3, 1) {
                        if avail_e >= e_cost && view.trophies >= t_cost {
                            return Some(ClientMessage::UpgradeBuilding { building_id: b.id });
                        }
                        // Save energy for Barrack Lv2 when safe (never stall defense in combat)
                        if view.hq_lvl == 1
                            && combat_total >= 1
                            && !view.in_combat
                            && view.enemy_threat_power <= 1.0
                            && view.energy >= e_cost * 0.65
                        {
                            return None;
                        }
                    }
                }
            }
        }

        let engine_t_cost = self.engine_trophy_cost(view.engines as i32);
        let node_t_cost = self.node_trophy_cost(view.nodes as i32);

        // Utility-driven build candidates (zero hard caps on Nodes, Generators, or Engines!)
        let mut best_build: Option<(f32, u8)> = None;
        let mut consider_build = |bk: u8, score: f32, avail_e: f32, trophies: f32| {
            let e_cost = self.building_build_cost(bk);
            let t_cost = match bk {
                5 => node_t_cost,
                6 => engine_t_cost,
                _ => 0.0,
            };
            if avail_e >= e_cost && trophies >= t_cost && best_build.is_none_or(|(bs, _)| score > bs)
            {
                best_build = Some((score, bk));
            }
        };

        // 2a. Generator candidate (kind 1): Lv1 safe opener, then real energy balance scaled by `greed`
        if free_rhombuses > 0 {
            if view.hq_lvl <= 1 {
                if view.gens < lv1_gen_limit.min(3) {
                    consider_build(1, 0.92, avail_e, view.trophies);
                } else if profile.allow_lv1_greedy_gens
                    && view.gens == lv1_gen_limit
                    && view.turrets >= 3
                    && has_lv2_barrack
                {
                    consider_build(1, 0.72 + 0.15 * ch.greed, avail_e, view.trophies);
                }
            } else if view.energy_income < target_income && !tank_nearly_full {
                let deficit = ((target_income - view.energy_income) / target_income.max(1.0)).clamp(0.0, 1.0);
                let gen_score = (0.52 + 0.52 * deficit) * (0.75 + 0.45 * ch.greed);
                consider_build(1, gen_score, avail_e, view.trophies);
            } else if view.gens < 2 {
                consider_build(1, 0.72, avail_e, view.trophies);
            }
        }

        // 2b. Node expansion candidate (kind 5): unbounded growth driven by `expand_drive` & hex pressure
        let allow_node_on_hq = view.hq_lvl >= 3
            || (view.hq_lvl == 2
                && free_hexes <= 2
                && (ch.expand_drive >= 0.50 || view.trophies < next_hq_t_cost * 0.55));
        if allow_node_on_hq && free_hexes > 0 && (!view.in_combat || free_hexes <= 1) {
            let hex_pressure = match free_hexes {
                0..=1 => 1.25,
                2 => 0.85,
                3..=4 => 0.62,
                _ => 0.35,
            };
            let hq_pen = if saving_for_hq { 0.45 } else { 1.0 };
            let mut node_score = hex_pressure * (0.45 + 0.70 * ch.expand_drive) * hq_pen;
            if view.hq_lvl >= 3 && free_hexes == 1 && !saving_for_hq {
                node_score = node_score.max(0.86);
            }
            consider_build(5, node_score, avail_e, view.trophies);
        }

        // Always reserve the last hex at HQ Lv3 once a combat core exists so no profile ever soft-locks at free_hexes == 0.
        let reserve_last_hex = view.hq_lvl >= 3 && free_hexes == 1 && combat_total >= 4;

        // Engine ROI comparison (new Lv1 engine vs upgrading best existing engine, factoring free hexes)
        let eng_cfg = self.config.building_by_kind(6);
        let eng_lvl1_thrust = eng_cfg
            .and_then(|c| c.levels.first())
            .map(|l| l.thrust)
            .unwrap_or(950.0);
        let eng_new_e = self.building_build_cost(6);
        let hex_pen_base = match free_hexes {
            0..=2 => 180.0_f32,
            3..=4 => 65.0,
            _ => 20.0,
        };
        let eng_hex_pen = (hex_pen_base + (view.engines as f32) * 45.0) * (0.75 + 0.50 * ch.upgrade_drive);
        let roi_new_engine = eng_lvl1_thrust / (eng_new_e * 0.35 + engine_t_cost + eng_hex_pen).max(1.0);
        let best_eng_upg_roi = view
            .own_buildings
            .iter()
            .filter(|b| b.kind == 6 && b.level < max_allowed)
            .filter_map(|b| {
                let (e_c, t_c) = self.building_upgrade_cost(6, b.level)?;
                let cur_t = eng_cfg
                    .and_then(|c| c.levels.get(usize::from(b.level.saturating_sub(1))))
                    .map(|l| l.thrust)
                    .unwrap_or(950.0);
                let nxt_t = eng_cfg
                    .and_then(|c| c.levels.get(usize::from(b.level)))
                    .map(|l| l.thrust)
                    .unwrap_or(cur_t + 700.0);
                let dt = (nxt_t - cur_t).max(1.0);
                Some(dt / (e_c * 0.35 + t_c).max(1.0))
            })
            .fold(0.0_f32, f32::max);
        let new_engine_beats_upg = best_eng_upg_roi <= 0.0 || roi_new_engine >= best_eng_upg_roi;

        // 2c. Engine candidate (kind 6): size-gated (<= 1 per 4 combat modules) + ROI vs upgrading existing engine
        if view.hq_lvl >= 2
            && free_hexes > 0
            && !reserve_last_hex
            && view.engines * 4 <= combat_total.max(4)
            && profile.target_base_speed > 1.0
            && ch.mobility_drive > 0.05
            && view.base_speed < profile.target_base_speed * 0.85
            && combat_total >= 2
        {
            let speed_def = ((profile.target_base_speed - view.base_speed)
                / profile.target_base_speed)
                .clamp(0.0, 1.0);
            let hq_pen = if saving_for_hq { 0.50 } else { 1.0 };
            let roi_adj = if new_engine_beats_upg { 0.08 } else { -0.10 };
            let eng_score =
                ((0.48 + 0.55 * speed_def) * (0.50 + 0.65 * ch.mobility_drive) + roi_adj) * hq_pen;
            consider_build(6, eng_score, avail_e, view.trophies);
        }

        // 2d. Combat module candidate (Turret kind 2 or Barrack kind 3)
        if free_hexes > 0 && !reserve_last_hex {
            let bk = if profile.barrack_share > 0.0 && view.barracks == 0 {
                3_u8
            } else if profile.turret_share > 0.0 && view.turrets == 0 && combat_total >= 1 {
                2_u8
            } else if (view.turrets as f32) < (combat_total as f32 + 1.0) * profile.turret_share {
                2_u8
            } else if profile.barrack_share > 0.0 {
                3_u8
            } else {
                2_u8
            };
            let spam_pen = if under_upgraded_combat >= 4 { 0.14 } else { 0.0 };
            let combat_score = if combat_total < 2 {
                0.90
            } else {
                (0.70 + 0.22 * (1.0 - ch.upgrade_drive) - spam_pen).max(0.45)
            };
            consider_build(bk, combat_score, avail_e, view.trophies);
        }

        // 3. Upgrade candidate: scaled by `upgrade_drive` (depth vs width)
        let upg_mult = 0.72 + 0.48 * ch.upgrade_drive;
        let mut best_upg: Option<(f32, u32)> = None;
        for b in &view.own_buildings {
            if b.kind == 0 || b.level >= max_allowed {
                continue;
            }
            let Some((e_cost, t_cost)) = self.building_upgrade_cost(b.kind, b.level) else {
                continue;
            };
            if avail_e < e_cost || view.trophies < t_cost {
                continue;
            }
            if b.kind == 6 && saving_for_hq {
                continue;
            }
            let raw_score = match b.kind {
                3 => {
                    if b.level == 1 {
                        0.88
                    } else if b.level == 2 && !has_lv3_barrack && view.hq_lvl >= 3 {
                        0.87 // Unlock Titans on HQ Lv3 even for wide-expansion profiles
                    } else {
                        0.74 * upg_mult
                    }
                }
                2 => (if view.in_combat { 0.84 } else { 0.76 }) * upg_mult,
                6 => {
                    if profile.target_base_speed > 1.0 && view.base_speed < profile.target_base_speed * 0.92 {
                        let roi_adj = if !new_engine_beats_upg { 0.10 } else { -0.05 };
                        (0.64 + 0.36 * ch.mobility_drive) * upg_mult + roi_adj
                    } else {
                        0.35
                    }
                }
                1 => {
                    if view.energy_income < target_income {
                        (0.62 + 0.36 * ch.greed) * (if view.in_combat { 0.80 } else { 1.0 })
                    } else {
                        0.42 * ch.greed * upg_mult
                    }
                }
                5 => (if b.level == 1 { 0.70 } else { 0.62 }) * upg_mult,
                _ => 0.40,
            };
            if best_upg.is_none_or(|(bs, _)| raw_score > bs) {
                best_upg = Some((raw_score, b.id));
            }
        }

        // V12: If solve_hex_slot returns None (e.g. ruins blocking slots), fall back to best_upg
        match (best_upg, best_build) {
            (Some((us, bid)), Some((bs, _))) if us >= bs => {
                Some(ClientMessage::UpgradeBuilding { building_id: bid })
            }
            (upg_opt, Some((_, bk))) => self
                .solve_hex_slot(pid, bk, view, profile)
                .map(|(rx, ry)| ClientMessage::Build {
                    building_kind: bk,
                    rel_x: rx,
                    rel_y: ry,
                })
                .or_else(|| {
                    upg_opt.map(|(_, bid)| ClientMessage::UpgradeBuilding { building_id: bid })
                }),
            (Some((_, bid)), None) => Some(ClientMessage::UpgradeBuilding { building_id: bid }),
            (None, None) => None,
        }
    }

    fn eval_point_repair(
        &self,
        view: &BotView,
        profile: &BotProfile,
        budget: &EnergyBudget,
        mission: &SquadMissionState,
    ) -> Option<ClientMessage> {
        let pres = profile.ch.preservation;
        if pres <= 0.05 {
            return None;
        }
        let per_hp = self.config.world.repair_energy_per_hp.max(0.01);
        let in_fight = view.in_combat || view.enemy_threat_power > 0.5;
        let dps_limit = 2.0 + 2.5 * pres;
        let heavy_dps = mission.recent_dps_pct_per_sec >= dps_limit;
        let winning_trade = view.own_turret_power + view.defending_unit_power >= view.enemy_threat_power * 1.05;

        if budget.spendable < per_hp * 55.0 {
            return None;
        }

        let thr = (0.55 + 0.30 * pres - if in_fight { 0.08 } else { 0.0 }).clamp(0.45, 0.88);
        let mut best: Option<(f32, u32)> = None;
        for b in &view.own_buildings {
            if b.hp >= b.max_hp || b.repairing {
                continue;
            }
            if in_fight {
                let can_repair_turret = pres >= 0.40 && (winning_trade || pres >= 0.80) && !heavy_dps;
                let is_key = b.kind == 0 || b.kind == 5 || (b.kind == 2 && can_repair_turret);
                if !is_key {
                    continue;
                }
                if heavy_dps && b.kind != 0 && b.kind != 5 {
                    continue;
                }
            }
            let ratio = (b.hp as f32) / (b.max_hp.max(1) as f32);
            if ratio > thr {
                continue;
            }
            let missing_hp = (b.max_hp - b.hp) as f32;
            if budget.spendable < missing_hp * per_hp * 0.45 && b.kind != 0 {
                continue;
            }
            let prio = match b.kind {
                0 => (1.0 - ratio) * 1.20,
                5 => (1.0 - ratio) * 0.95,
                2 => (1.0 - ratio) * (0.50 + 0.35 * pres),
                3 => (1.0 - ratio) * 0.45,
                _ => (1.0 - ratio) * 0.30,
            };
            if best.is_none_or(|(bp, _)| prio > bp) {
                best = Some((prio, b.id));
            }
        }
        best.map(|(_, bid)| ClientMessage::RepairBuilding { building_id: bid })
    }

    fn eval_escape_tp(
        &mut self,
        pid: PlayerId,
        view: &BotView,
        profile: &BotProfile,
        budget: &EnergyBudget,
        memory: &HashMap<PlayerId, BotKnownTarget>,
        mission: &SquadMissionState,
    ) -> Option<(f32, f32)> {
        let hq_ratio = (view.hq_hp as f32) / (view.hq_max_hp.max(1) as f32);
        let own_def = (view.own_turret_power + view.defending_unit_power).max(1.5);

        // Don't panic-TP from 1-2 stray drones: require real local overwhelm (> 1.3x)
        let enemy_local_power = view.enemy_non_hive_threat_power
            + if view.turrets < 2 { view.enemy_hive_threat_power * 0.6 } else { 0.0 };

        let pres = profile.ch.preservation;
        let total_hp_ratio = (view.own_total_hp as f32) / (view.own_total_max_hp.max(1) as f32);
        let turret_overwhelm_mult = 1.45 - 0.35 * pres;
        // Mobile bases (>= 85 px/s) with healthy HQ (> 65%) and intact modules (> 72%) disengage using Engines first
        let prefer_engine_retreat =
            view.base_speed >= 85.0 && hq_ratio > 0.65 && total_hp_ratio > 0.72;
        let turret_drop_threat = !prefer_engine_retreat
            && view.visible_zones.iter().any(|&(tid, ex, ey, er, is_hive, shield_sec)| {
                if is_hive || shield_sec > 0.0 {
                    return false;
                }
                let d = (ex - view.own_zone.x).hypot(ey - view.own_zone.y);
                let close = d <= view.own_zone.radius + er + 260.0;
                close
                    && memory.get(&tid).is_some_and(|kt| {
                        kt.turret_power > view.own_turret_power * turret_overwhelm_mult
                            && kt.turret_power >= 4.0
                    })
            });

        // Fast turret cruisers (>125 px/s) kite pure Titan pushes without burning EscapeTP
        let non_titan_threat_near = view.visible_enemy_units.iter().any(|eu| {
            eu.kind != 2
                && (eu.x - view.own_zone.x).hypot(eu.y - view.own_zone.y)
                    <= view.own_zone.radius + 260.0
        });
        let can_kite_titans = view.base_speed > 125.0
            && view.turrets >= 2
            && !non_titan_threat_near
            && hq_ratio > 0.65
            && !turret_drop_threat;

        let losing_local_fight = !can_kite_titans && enemy_local_power > own_def * (1.40 - 0.25 * pres) && enemy_local_power >= 3.0;
        let fast_outer_collapse = losing_local_fight
            && (mission.recent_dps_pct_per_sec >= (4.8 - 1.5 * pres)
                || total_hp_ratio < (0.62 + 0.14 * pres));
        let hq_crit_thr = 0.42 + 0.14 * pres;
        let critical = (losing_local_fight && hq_ratio < (0.60 + 0.16 * pres))
            || fast_outer_collapse
            || hq_ratio < hq_crit_thr
            || turret_drop_threat;

        if !critical || view.energy < budget.escape_tp_cost_est * 0.85 {
            return None;
        }

        // Respect teleport charge (1.05s) and strict min_r = ring_border + zone_radius + 60
        let ring_border = match view.hq_lvl {
            0 | 1 => 0.0,
            2 => self.config.world.ring1_radius,
            _ => self.config.world.ring2_radius,
        };
        let min_r = if ring_border > 0.0 {
            (ring_border + view.own_zone.radius + self.config.world.ring_margin)
                .max(self.min_radius_for_hq(view.hq_lvl, view.own_zone.radius))
        } else {
            0.0
        };
        let max_r = (self.config.world.map_radius - view.own_zone.radius - 40.0).max(min_r);
        let cur_ang = view.own_zone.y.atan2(view.own_zone.x);
        let r_eq = self.equilibrium_radius(pid);
        let target_r = r_eq.clamp(min_r, max_r);
        let wcfg = &self.config.world;

        let mut candidates: Vec<(f32, f32)> = Vec::with_capacity(16);
        for &(dx, dy) in view.squad_unit_positions.iter().step_by(2) {
            let r = dx.hypot(dy);
            let d = (dx - view.own_zone.x).hypot(dy - view.own_zone.y);
            if r >= min_r && r <= max_r && (400.0..=900.0).contains(&d) {
                candidates.push((dx, dy));
            }
        }
        let base_vr = self.base_vision_radius(pid, view.own_zone.radius);
        let step_dist = (base_vr - 24.0).clamp(400.0, 900.0);
        for k in 0..8 {
            let ang = cur_ang + (k as f32) * (TAU / 8.0);
            let tx = view.own_zone.x + ang.cos() * step_dist;
            let ty = view.own_zone.y + ang.sin() * step_dist;
            let tr = tx.hypot(ty);
            if tr >= min_r && tr <= max_r {
                candidates.push((tx, ty));
            } else {
                let tang = cur_ang + if k % 2 == 0 { 1.0 } else { -1.0 } * (step_dist / target_r.max(400.0));
                candidates.push((tang.cos() * target_r, tang.sin() * target_r));
            }
        }

        let mut best: Option<(f32, f32, f32)> = None;
        for (tx, ty) in candidates {
            let tr = tx.hypot(ty);
            if tr < min_r || tr > max_r || !view.has_vision(tx, ty) || !self.bot_tp_point_clear(view, tx, ty) {
                continue;
            }
            let dist = (tx - view.own_zone.x).hypot(ty - view.own_zone.y);
            let cost = (wcfg.teleport_base_cost
                + (view.combat_level_sum as f32) * wcfg.teleport_module_cost
                + dist * wcfg.teleport_dist_factor
                + (tr - r_eq).abs() * wcfg.teleport_ring_penalty)
                .round();
            if view.energy < cost {
                continue;
            }
            let mut min_enemy_d = 1200.0_f32;
            for eu in &view.visible_enemy_units {
                let d = (tx - eu.x).hypot(ty - eu.y);
                if d < min_enemy_d {
                    min_enemy_d = d;
                }
            }
            for &(_, ex, ey, _, _, _) in &view.visible_zones {
                let d = (tx - ex).hypot(ty - ey);
                if d < min_enemy_d {
                    min_enemy_d = d;
                }
            }
            let cand_ring = Self::ring_for_radius_with(tr, wcfg.ring1_radius, wcfg.ring2_radius);
            let ring_pen = if cand_ring > view.hq_lvl { 500.0 } else { 0.0 };
            let safety_score = min_enemy_d - ring_pen;
            if best.is_none_or(|(bs, _, _)| safety_score > bs) {
                best = Some((safety_score, tx, ty));
            }
        }

        // Apply human aiming scatter (35..65 px) around the chosen escape spot
        if let Some((_, bx, by)) = best {
            let base_ang = self.rng.gen_range(0.0..TAU);
            let scatter_r = self.rng.gen_range(35.0_f32..=65.0_f32);
            for step in 0..4 {
                let ang = base_ang + (step as f32) * (TAU / 4.0);
                let sx = bx + ang.cos() * scatter_r;
                let sy = by + ang.sin() * scatter_r;
                if self.is_escape_tp_spot_valid(pid, view, sx, sy) {
                    return Some((sx, sy));
                }
            }
            return Some((bx, by));
        }
        None
    }

    fn is_escape_tp_spot_valid(&self, pid: PlayerId, view: &BotView, tx: f32, ty: f32) -> bool {
        let ring_border = match view.hq_lvl {
            0 | 1 => 0.0,
            2 => self.config.world.ring1_radius,
            _ => self.config.world.ring2_radius,
        };
        let min_r = if ring_border > 0.0 {
            (ring_border + view.own_zone.radius + self.config.world.ring_margin)
                .max(self.min_radius_for_hq(view.hq_lvl, view.own_zone.radius))
        } else {
            0.0
        };
        let max_r = (self.config.world.map_radius - view.own_zone.radius - 40.0).max(min_r);
        let tr = tx.hypot(ty);
        if tr < min_r || tr > max_r || !view.has_vision(tx, ty) || !self.bot_tp_point_clear(view, tx, ty) {
            return false;
        }
        let wcfg = &self.config.world;
        let r_eq = self.equilibrium_radius(pid);
        let dist = (tx - view.own_zone.x).hypot(ty - view.own_zone.y);
        let cost = (wcfg.teleport_base_cost
            + (view.combat_level_sum as f32) * wcfg.teleport_module_cost
            + dist * wcfg.teleport_dist_factor
            + (tr - r_eq).abs() * wcfg.teleport_ring_penalty)
            .round();
        view.energy >= cost
    }

    /// Unified base combat-readiness & HP-adjusted turret power (U2).
    /// Hysteresis above retreat thresholds ensures a battered bot repairs & recovers
    /// naturally instead of immediately re-engaging after an EscapeTP.
    fn is_base_combat_ready(view: &BotView, profile: &BotProfile) -> (bool, f32) {
        let hq_ratio = (view.hq_hp as f32) / (view.hq_max_hp.max(1) as f32);
        let total_hp_ratio = (view.own_total_hp as f32) / (view.own_total_max_hp.max(1) as f32);
        let min_hq = 0.65 + 0.20 * profile.ch.preservation;
        let min_total = 0.70 + 0.16 * profile.ch.preservation;
        let has_energy = view.energy >= view.turret_dps_drain * 2.5;
        let ready = hq_ratio >= min_hq && total_hp_ratio >= min_total && has_energy;
        let eff_tpwr = view.own_turret_power * total_hp_ratio.clamp(0.25, 1.0);
        (ready, eff_tpwr)
    }

    fn eval_base_focus_and_move(
        &self,
        view: &BotView,
        profile: &BotProfile,
        memory: &HashMap<PlayerId, BotKnownTarget>,
        _mission: &SquadMissionState,
    ) -> Option<ClientMessage> {
        let ring1_r = self.config.world.ring1_radius;
        let ring2_r = self.config.world.ring2_radius;
        let min_r = self.min_radius_for_hq(view.hq_lvl, view.own_zone.radius);
        let max_r = (self.config.world.map_radius - view.own_zone.radius - 30.0).max(min_r);
        let (base_ready, eff_tpwr) = Self::is_base_combat_ready(view, profile);
        let not_combat_ready = !base_ready;

        // 1. Mobile retreat / Titan kiting using base Engines
        if view.engines > 0 && view.base_speed >= 55.0 {
            let kite_r = view.own_zone.radius + if not_combat_ready { 340.0 } else { 270.0 };
            let kite_r2 = kite_r * kite_r;
            let mut tx_sum = 0.0_f32;
            let mut ty_sum = 0.0_f32;
            let mut threat_cnt = 0_u32;
            let own_def = (eff_tpwr + view.defending_unit_power).max(1.5);
            let overwhelmed = not_combat_ready
                || (profile.ch.preservation >= 0.40
                    && view.enemy_non_hive_threat_power > own_def * (1.25 - 0.35 * profile.ch.preservation));
            for eu in &view.visible_enemy_units {
                if !overwhelmed && (eu.kind != 2 || view.base_speed < 120.0) {
                    continue;
                }
                let dx = eu.x - view.own_zone.x;
                let dy = eu.y - view.own_zone.y;
                if dx * dx + dy * dy <= kite_r2 {
                    tx_sum += eu.x;
                    ty_sum += eu.y;
                    threat_cnt += 1;
                }
            }
            if not_combat_ready || profile.ch.preservation >= 0.40 {
                let t_mult = 1.35 - 0.30 * profile.ch.preservation;
                let zone_pad = if not_combat_ready { 400.0 } else { 300.0 };
                for &(tid, ex, ey, er, is_hive, shield_sec) in &view.visible_zones {
                    if is_hive || shield_sec > 0.5 {
                        continue;
                    }
                    let d = (ex - view.own_zone.x).hypot(ey - view.own_zone.y);
                    let enemy_stronger = memory.get(&tid).is_some_and(|kt| {
                        kt.turret_power > eff_tpwr * t_mult
                            && kt.turret_power >= 4.0
                    });
                    if d <= view.own_zone.radius + er + zone_pad && (not_combat_ready || enemy_stronger) {
                        tx_sum += ex * 3.0;
                        ty_sum += ey * 3.0;
                        threat_cnt += 3;
                    }
                }
            }
            if threat_cnt > 0 {
                let tcx = tx_sum / (threat_cnt as f32);
                let tcy = ty_sum / (threat_cnt as f32);
                let away_ang = (view.own_zone.y - tcy).atan2(view.own_zone.x - tcx);
                let mut best_kite: Option<(f32, f32, f32)> = None;
                for &delta in &[0.0_f32, 0.55, -0.55, 1.15, -1.15] {
                    let ang = away_ang + delta;
                    let mut kx = view.own_zone.x + ang.cos() * 380.0;
                    let mut ky = view.own_zone.y + ang.sin() * 380.0;
                    let kr = kx.hypot(ky);
                    if min_r > 0.0 && kr < min_r + 15.0 && kr > 0.001 {
                        kx = kx / kr * (min_r + 15.0);
                        ky = ky / kr * (min_r + 15.0);
                    } else if kr > max_r && kr > 0.001 {
                        kx = kx / kr * max_r;
                        ky = ky / kr * max_r;
                    }
                    let dist_titans = (kx - tcx).hypot(ky - tcy);
                    let mut min_zone_d = 900.0_f32;
                    for &(_, ex, ey, er, _, _) in &view.visible_zones {
                        let zd = (kx - ex).hypot(ky - ey) - (view.own_zone.radius + er);
                        if zd < min_zone_d {
                            min_zone_d = zd;
                        }
                    }
                    let k_score = dist_titans + min_zone_d.min(350.0) * 0.6;
                    if best_kite.is_none_or(|(bs, _, _)| k_score > bs) {
                        best_kite = Some((k_score, kx, ky));
                    }
                }
                if let Some((_, kx, ky)) = best_kite {
                    let already_moving = view.base_focus_building_id == 0
                        && view
                            .base_move_target
                            .is_some_and(|(mx, my)| (mx - kx).hypot(my - ky) <= 130.0);
                    if !already_moving {
                        return Some(ClientMessage::SetBaseMoveOrFocus {
                            target_x: kx,
                            target_y: ky,
                            focus_building_id: 0,
                        });
                    }
                    return None;
                }
            }
        }

        // U2 + V7: If damaged/low energy, cancel any leftover pursuit focus OR move target
        // so the bot stays put to repair instead of flying back toward an old point.
        if not_combat_ready {
            let moving_far = view.base_move_target.is_some_and(|(mx, my)| {
                (mx - view.own_zone.x).hypot(my - view.own_zone.y) > 40.0
            });
            if view.base_focus_building_id != 0 || moving_far {
                return Some(ClientMessage::SetBaseMoveOrFocus {
                    target_x: view.own_zone.x,
                    target_y: view.own_zone.y,
                    focus_building_id: 0,
                });
            }
            return None;
        }

        if view.turrets < 2 {
            return None;
        }

        // 2. Cruise to Beacons (including 20s telegraph) & focus active Beacons with turrets
        let mut best_beacon: Option<(f32, u32, f32, f32)> = None;
        if view.engines > 0 && view.base_speed >= 45.0 && profile.w_beacon >= 0.5 {
            let max_beacon_cruise = (view.base_speed * 22.0).clamp(1200.0, 3200.0);
            for a in &view.attractors {
                let a_r = a.x.hypot(a.y);
                if min_r > 0.0 && a_r < min_r - 160.0 {
                    continue;
                }
                let a_ring = Self::ring_for_radius_with(a_r, ring1_r, ring2_r);
                if a_ring > view.hq_lvl + 1 {
                    continue;
                }
                let d = (a.x - view.own_zone.x).hypot(a.y - view.own_zone.y);
                if d > max_beacon_cruise {
                    continue;
                }
                let blocked_by_stronger_turrets = view.visible_zones.iter().any(|&(tid, ex, ey, _, is_hive, shield_sec)| {
                    if is_hive || shield_sec > 0.5 || (ex - a.x).hypot(ey - a.y) > 440.0 {
                        return false;
                    }
                    let vis_t = view
                        .visible_enemy_buildings
                        .iter()
                        .filter(|b| b.1 == tid && b.2 == 2)
                        .count();
                    memory.get(&tid).is_some_and(|kt| {
                        vis_t.max(usize::from(kt.turrets)) >= view.turrets
                            || kt.turret_power >= view.own_turret_power * 1.05
                    })
                });
                if blocked_by_stronger_turrets {
                    continue;
                }
                let is_telegraph = a.telegraph_left_sec > 0.0;
                let ring_match = if a_ring == view.hq_lvl {
                    1.20
                } else if a_ring > view.hq_lvl {
                    0.72
                } else {
                    0.90
                };
                let phase = if is_telegraph { 1.12 } else { 1.20 };
                let u = ((0.74 * phase * ring_match) / (1.0 + d / 2400.0))
                    * profile.w_beacon.min(1.5)
                    * if profile.turret_share >= 0.80 { 1.15 } else { 0.92 };
                if is_telegraph {
                    let stand_d = view.own_zone.radius + 175.0;
                    let ang = (view.own_zone.y - a.y).atan2(view.own_zone.x - a.x);
                    let mut sx = a.x + ang.cos() * stand_d;
                    let mut sy = a.y + ang.sin() * stand_d;
                    let sr = sx.hypot(sy);
                    if min_r > 0.0 && sr < min_r + 10.0 && sr > 0.001 {
                        sx = sx / sr * (min_r + 10.0);
                        sy = sy / sr * (min_r + 10.0);
                    } else if sr > max_r && sr > 0.001 {
                        sx = sx / sr * max_r;
                        sy = sy / sr * max_r;
                    }
                    if best_beacon.is_none_or(|(bu, _, _, _)| u > bu) {
                        best_beacon = Some((u, 0, sx, sy));
                    }
                } else if best_beacon.is_none_or(|(bu, _, _, _)| u > bu) {
                    best_beacon = Some((u, a.id, a.x, a.y));
                }
            }
        }

        // 4. Focus & pursue visible UNSHIELDED enemy player bases (strict shield filter)
        let max_engage_d = if view.engines > 0 {
            (view.base_speed * 6.5 + 380.0).max(1150.0)
        } else {
            520.0
        };
        let mut best_enemy: Option<(f32, u32, f32, f32)> = None;
        for &(tid, ex, ey, _er, is_hive, shield_sec) in &view.visible_zones {
            if shield_sec > 0.0 || is_hive {
                continue;
            }
            let d = (ex - view.own_zone.x).hypot(ey - view.own_zone.y);
            if d > max_engage_d {
                continue;
            }
            let vis_turrets = view
                .visible_enemy_buildings
                .iter()
                .filter(|b| b.1 == tid && b.2 == 2)
                .count();
            let (enemy_turrets, enemy_tpwr, enemy_def) = memory
                .get(&tid)
                .map(|m| {
                    (
                        vis_turrets.max(usize::from(m.turrets)),
                        m.turret_power,
                        m.turret_power + m.defending_unit_power * 0.65,
                    )
                })
                .unwrap_or((vis_turrets, 6.0, 8.0));
            if enemy_turrets >= view.turrets
                || enemy_tpwr >= eff_tpwr * 0.95
                || eff_tpwr < enemy_def * 0.95
            {
                continue;
            }
            let focus_b = view
                .visible_enemy_buildings
                .iter()
                .filter(|b| b.1 == tid)
                .min_by_key(|b| match b.2 {
                    0 => 0_u8,
                    3 => 1,
                    2 => 2,
                    5 => 3,
                    6 => 4,
                    _ => 5,
                });
            let Some(&(bid, _, _, bx, by, _)) = focus_b else {
                continue;
            };
            let score = ((eff_tpwr / enemy_def.max(1.0)).min(2.2) * 0.45)
                / (1.0 + d / 900.0)
                * if profile.turret_share >= 0.80 { 1.35 } else { 1.0 };
            if best_enemy.is_none_or(|(bs, _, _, _)| score > bs) {
                best_enemy = Some((score, bid, bx, by));
            }
        }

        let chosen = match (best_beacon, best_enemy) {
            (Some(b), Some(e)) => if b.0 >= e.0 { Some(b) } else { Some(e) },
            (Some(b), None) => Some(b),
            (None, Some(e)) => Some(e),
            (None, None) => None,
        }?;

        let (_, bid, bx, by) = chosen;
        if bid != 0 {
            if view.base_focus_building_id == bid {
                return None;
            }
        } else {
            let at_or_moving = (view.own_zone.x - bx).hypot(view.own_zone.y - by) <= 90.0
                || (view.base_focus_building_id == 0
                    && view
                        .base_move_target
                        .is_some_and(|(mx, my)| (mx - bx).hypot(my - by) <= 120.0));
            if at_or_moving {
                return None;
            }
        }
        Some(ClientMessage::SetBaseMoveOrFocus {
            target_x: bx,
            target_y: by,
            focus_building_id: bid,
        })
    }

    fn is_offensive_drop_spot_affordable(
        &self,
        pid: PlayerId,
        view: &BotView,
        budget: &EnergyBudget,
        tx: f32,
        ty: f32,
    ) -> bool {
        let min_r = self.min_radius_for_hq(view.hq_lvl, view.own_zone.radius);
        let max_r = (self.config.world.map_radius - view.own_zone.radius - 20.0).max(min_r);
        let tr = tx.hypot(ty);
        if tr < min_r || tr > max_r || !view.has_vision(tx, ty) || !self.bot_tp_point_clear(view, tx, ty) {
            return false;
        }
        let wcfg = &self.config.world;
        let r_eq = self.equilibrium_radius(pid);
        let dist = (tx - view.own_zone.x).hypot(ty - view.own_zone.y);
        let cost = (wcfg.teleport_base_cost
            + (view.combat_level_sum as f32) * wcfg.teleport_module_cost
            + dist * wcfg.teleport_dist_factor
            + (tr - r_eq).abs() * wcfg.teleport_ring_penalty)
            .round();
        let escape_reserve = if view.hq_lvl >= 2 {
            budget.escape_tp_cost_est * 0.5
        } else {
            0.0
        };
        view.energy >= cost + view.turret_dps_drain * 5.5 + escape_reserve
    }

    fn pick_scattered_drop_spot(
        &mut self,
        pid: PlayerId,
        view: &BotView,
        budget: &EnergyBudget,
        base_tx: f32,
        base_ty: f32,
    ) -> Option<(f32, f32)> {
        let min_r = self.min_radius_for_hq(view.hq_lvl, view.own_zone.radius);
        let max_r = (self.config.world.map_radius - view.own_zone.radius - 20.0).max(min_r);
        let base_ang = self.rng.gen_range(0.0..TAU);
        let scatter_r = self.rng.gen_range(45.0_f32..=70.0_f32);
        for step in 0..6 {
            let ang = base_ang + (step as f32) * (TAU / 6.0);
            let mut tx = base_tx + ang.cos() * scatter_r;
            let mut ty = base_ty + ang.sin() * scatter_r;
            let tr = tx.hypot(ty);
            if tr < min_r && tr > 0.001 {
                tx = tx / tr * (min_r + 6.0);
                ty = ty / tr * (min_r + 6.0);
            } else if tr > max_r && tr > 0.001 {
                tx = tx / tr * max_r;
                ty = ty / tr * max_r;
            }
            if self.is_offensive_drop_spot_affordable(pid, view, budget, tx, ty) {
                return Some((tx, ty));
            }
        }
        None
    }

    fn plan_offensive_base_drop(
        &mut self,
        pid: PlayerId,
        view: &BotView,
        profile: &BotProfile,
        budget: &EnergyBudget,
        memory: &HashMap<PlayerId, BotKnownTarget>,
    ) -> Option<(PlayerId, (f32, f32), (f32, f32))> {
        if view.turrets < 2 {
            return None;
        }
        let (base_ready, eff_tpwr) = Self::is_base_combat_ready(view, profile);
        if !base_ready {
            return None;
        }
        let min_r = self.min_radius_for_hq(view.hq_lvl, view.own_zone.radius);
        let zone_clearance = self.config.world.teleport_zone_clearance;
        let engine_approach_dist = if view.base_speed > 1.0 {
            view.base_speed * 6.0
        } else {
            0.0
        };

        // BorderBully: jump to inner ring edge if far beyond Engine cruise time (>6s)
        if profile.prefer_border_camp && view.hq_lvl >= 2 {
            let own_r = view.own_zone.x.hypot(view.own_zone.y);
            if own_r > min_r + engine_approach_dist.max(320.0) {
                let ang = view.own_zone.y.atan2(view.own_zone.x);
                let tx = ang.cos() * (min_r + 15.0);
                let ty = ang.sin() * (min_r + 15.0);
                if let Some(spot) = self.pick_scattered_drop_spot(pid, view, budget, tx, ty) {
                    return Some((0, (0.0, 0.0), spot));
                }
            }
        }

        let min_ratio = if profile.turret_share >= 0.80 { 1.05 } else { 1.15 };
        let close_skip_pad = engine_approach_dist.max(if profile.turret_share >= 0.80 {
            90.0
        } else {
            120.0
        });

        let mut best: Option<(f32, PlayerId, (f32, f32), (f32, f32))> = None;
        for &(tid, ex, ey, er, is_hive, shield_sec) in &view.visible_zones {
            // Strict shield filter: NEVER base-drop onto a shielded target!
            if shield_sec > 0.0 || is_hive {
                continue;
            }
            let Some(kt) = memory.get(&tid) else {
                continue;
            };
            let vis_turrets = view
                .visible_enemy_buildings
                .iter()
                .filter(|b| b.1 == tid && b.2 == 2)
                .count();
            let target_turrets = vis_turrets.max(usize::from(kt.turrets));
            if target_turrets >= view.turrets || kt.turret_power >= eff_tpwr * 0.95 {
                continue;
            }
            let enemy_def = kt.turret_power + kt.defending_unit_power * 0.7;
            if eff_tpwr < enemy_def * min_ratio {
                continue;
            }
            let cur_d = (ex - view.own_zone.x).hypot(ey - view.own_zone.y);
            let ideal_d = view.own_zone.radius + er + zone_clearance + 14.0;
            if cur_d <= ideal_d + close_skip_pad {
                continue;
            }
            let ang = (view.own_zone.y - ey).atan2(view.own_zone.x - ex);
            let tx = ex + ang.cos() * ideal_d;
            let ty = ey + ang.sin() * ideal_d;
            if let Some(spot) = self.pick_scattered_drop_spot(pid, view, budget, tx, ty) {
                let ratio = (view.own_turret_power / enemy_def.max(1.0)).min(2.5) / 2.5;
                if best.is_none_or(|(bu, _, _, _)| ratio > bu) {
                    best = Some((ratio, tid, (ex, ey), spot));
                }
            }
        }
        best.map(|(_, tid, epos, spot)| (tid, epos, spot))
    }

    // =========================================================================
    // CONTOUR 2: SquadMissionController (7 missions + hysteresis + anti-spam)
    // =========================================================================

    fn plan_squad_mission_controller(
        &self,
        profile: &BotProfile,
        view: &BotView,
        memory: &HashMap<PlayerId, BotKnownTarget>,
        mission: &mut SquadMissionState,
        scout_ang: &mut f32,
    ) -> Vec<BotAction> {
        let mut actions: Vec<BotAction> = Vec::with_capacity(2);
        if view.own_units_count == 0 {
            mission.mission = SquadMission::Rally;
            mission.last_cmd_focus_id = None;
            mission.last_cmd_target_pos = None;
            return actions;
        }

        let now = view.tick;
        let has_active_squad = !view.live_squads.is_empty();
        let squad_pos = view
            .live_squads
            .first()
            .map(|&(_, _, sx, sy)| (sx, sy))
            .unwrap_or((view.own_zone.x, view.own_zone.y));

        // Hungry Lv1 launch threshold vs Lv2-3 wave threshold (driven by `aggression`)
        let cap = usize::from(view.unit_cap).max(1);
        let wave_ready_slots = if view.hq_lvl <= 1 {
            // Lv1 hungry threshold: 3-4 slots (or >= 50% cap) so bots immediately fight for 35% combat energy
            ((cap * 50) / 100).clamp(3, 4).min(cap)
        } else {
            ((cap * profile.ch.wave_cap_pct()) / 100).max(4).min(cap)
        };
        let wave_ready = view.own_unit_slots >= wave_ready_slots || (has_active_squad && view.own_unit_slots >= 3);

        // Check if our squad is currently finishing a low-HP (< 15%) HQ or Beacon (suppresses DefendHome)
        let finishing_critical_obj = match mission.mission {
            SquadMission::ContestBeacon => view.attractors.iter().any(|a| {
                a.id == mission.target_attractor_id
                    && a.telegraph_left_sec <= 0.0
                    && (a.hp as f32) / (a.max_hp.max(1) as f32) < 0.15
            }),
            SquadMission::SiegeBase | SquadMission::RaidHive => memory
                .get(&mission.target_player_id)
                .is_some_and(|kt| {
                    (view.survival_sec - kt.observed_at_sec) <= 5.0
                        && (kt.hq_hp as f32) / (kt.hq_max_hp.max(1) as f32) < 0.15
                }),
            _ => false,
        };

        // 0. Pressure-field safety recall: pull squad out if dragged too deep into a lower ring
        // Depth threshold scales smoothly with `risk_tolerance` (BorderBully tolerates deeper raids, still recalls!)
        let active_sq_early = view.live_squads.first().map(|&(sq, _, _, _)| sq);
        if view.hq_lvl >= 2 {
            let border_r = if view.hq_lvl == 2 {
                self.config.world.ring1_radius
            } else {
                self.config.world.ring2_radius
            };
            let recall_depth = profile.ch.radiation_recall_depth();
            if let Some(sq) = active_sq_early {
                if squad_pos.0.hypot(squad_pos.1) < border_r - recall_depth {
                    if now.saturating_sub(mission.last_cmd_tick) >= 30 || mission.mission != SquadMission::Rally {
                        mission.mission = SquadMission::Rally;
                        mission.commit_until_tick = now + 60;
                        mission.last_cmd_tick = now;
                        mission.last_cmd_target_pos = Some((view.own_zone.x, view.own_zone.y));
                        mission.last_cmd_focus_id = Some(0);
                        actions.push(BotAction::Cmd(ClientMessage::ArmyCommand {
                            squad: sq,
                            mode: 0,
                            target_x: 0.0,
                            target_y: 0.0,
                        }));
                    }
                    if view.reinforce_squad.is_some() {
                        actions.push(BotAction::Cmd(ClientMessage::ArmyCommand {
                            squad: 0,
                            mode: 2,
                            target_x: 0.0,
                            target_y: 0.0,
                        }));
                    }
                    return actions;
                }
            }
        }

        // 1. Check critical interrupt: DefendHome
        let defend_prop = self.eval_mission_defend_home(view, profile, mission, finishing_critical_obj);
        // 2. Check Beacon contest
        let beacon_prop = if wave_ready {
            self.eval_mission_contest_beacon(view, profile, squad_pos)
        } else {
            None
        };
        // 3. Check SiegeBase (strictly unshielded shield_sec <= 0.1!)
        let siege_prop = if wave_ready {
            self.eval_mission_siege_base(view, profile, memory, squad_pos, mission)
        } else {
            None
        };
        // 4. Check RaidHive (Lv1-2 with >= 2 Archers or damaged Hive)
        let hive_prop = if wave_ready {
            self.eval_mission_raid_hive(view, profile, memory, squad_pos)
        } else {
            None
        };
        // 5. Check Scout (steady 10s sector/heat/top3 patrol)
        let scout_prop = if wave_ready || (profile.turret_share >= 0.80 && view.own_units_count >= 1) {
            self.eval_mission_scout(view, profile, mission, squad_pos, scout_ang)
        } else {
            None
        };
        // 6. Fallback Rally (gather wave at home)
        let rally_prop = MissionProposal {
            mission: SquadMission::Rally,
            utility: 0.25,
            target_player_id: 0,
            target_attractor_id: 0,
            target_pos: (view.own_zone.x, view.own_zone.y),
            focus_building_id: 0,
            want_reinforce: false,
            commit_ticks: 40,
            recall_home: has_active_squad
                && (squad_pos.0 - view.own_zone.x).hypot(squad_pos.1 - view.own_zone.y)
                    > view.own_zone.radius + 200.0,
        };

        // V9: Check whether the CURRENT mission is still valid AND still has a valid proposal
        let current_prop_opt = match mission.mission {
            SquadMission::DefendHome => defend_prop,
            SquadMission::ContestBeacon => beacon_prop,
            SquadMission::SiegeBase => siege_prop,
            SquadMission::RaidHive => hive_prop,
            SquadMission::Scout => scout_prop,
            SquadMission::Rally => Some(rally_prop),
        };
        let current_valid = current_prop_opt.is_some()
            && self.is_current_mission_valid(view, profile, memory, mission, squad_pos, wave_ready);

        // Pick best candidate among all evaluated proposals
        let mut best = rally_prop;
        for cand in [defend_prop, beacon_prop, siege_prop, hive_prop, scout_prop]
            .into_iter()
            .flatten()
        {
            if cand.utility > best.utility {
                best = cand;
            }
        }

        // Hysteresis gate:
        let is_critical_interrupt = best.mission == SquadMission::DefendHome;

        let allow_switch = if best.mission == mission.mission {
            // Same mission type: allow updating focus/waypoint cleanly (deduped below)
            true
        } else if !current_valid || is_critical_interrupt {
            true
        } else if now >= mission.commit_until_tick
            && best.utility >= (mission.last_mission_utility * 1.5).max(0.35)
        {
            true
        } else {
            false
        };

        // If switch blocked by hysteresis, keep current mission's proposal
        let chosen = if allow_switch {
            if best.mission != mission.mission {
                mission.mission = best.mission;
                mission.target_player_id = best.target_player_id;
                mission.target_attractor_id = best.target_attractor_id;
                mission.target_pos = Some(best.target_pos);
                mission.commit_until_tick = now + best.commit_ticks;
                mission.last_mission_utility = best.utility;
                if best.mission == SquadMission::DefendHome {
                    mission.defend_hold_until_tick = now + 90;
                }
            } else {
                mission.last_mission_utility = best.utility;
                if best.target_player_id != 0 {
                    mission.target_player_id = best.target_player_id;
                }
                if best.target_attractor_id != 0 {
                    mission.target_attractor_id = best.target_attractor_id;
                }
                mission.target_pos = Some(best.target_pos);
            }
            best
        } else {
            current_prop_opt.unwrap_or(rally_prop)
        };

        // Emit Squad Movement / Focus / Recall command with strict Anti-Spam Deduplication:
        let active_sq = view.live_squads.first().map(|&(sq, _, _, _)| sq);
        if chosen.recall_home {
            let recently_recalled = mission.last_cmd_focus_id == Some(0)
                && mission.last_cmd_target_pos.is_some_and(|(lx, ly)| {
                    (lx - view.own_zone.x).hypot(ly - view.own_zone.y) < 80.0
                })
                && now.saturating_sub(mission.last_cmd_tick) < 60;
            if let Some(sq) = active_sq {
                if !recently_recalled {
                    mission.last_cmd_tick = now;
                    mission.last_cmd_target_pos = Some((view.own_zone.x, view.own_zone.y));
                    mission.last_cmd_focus_id = Some(0);
                    actions.push(BotAction::Cmd(ClientMessage::ArmyCommand {
                        squad: sq,
                        mode: 0,
                        target_x: 0.0,
                        target_y: 0.0,
                    }));
                }
            }
        } else if !matches!(chosen.mission, SquadMission::Rally | SquadMission::DefendHome) {
            // V4: DefendHome hold phase never emits mode:1 (which would pull garrison into squad 1)
            let (tx, ty) = chosen.target_pos;
            let fbid = chosen.focus_building_id;
            let hits_shield = self.point_inside_shielded_zone(view, tx, ty);

            // V3: If active squad is tiny while idle garrison accumulated a wave (reinforce OFF),
            // send squad=0 to merge garrison into squad 1 instead of stranding garrison at home.
            let merge_garrison = active_sq.is_some()
                && view.reinforce_squad.is_none()
                && view.garrison_count >= 4
                && view.active_squad_slots <= view.garrison_count;
            let cmd_squad = if merge_garrison {
                0
            } else {
                active_sq.unwrap_or(0)
            };

            let same_focus = fbid != 0
                && !merge_garrison
                && mission.last_cmd_focus_id == Some(fbid)
                && (active_sq.is_some() || now.saturating_sub(mission.last_cmd_tick) < 60);
            let same_spot = fbid == 0
                && !merge_garrison
                && mission.last_cmd_focus_id == Some(0)
                && mission
                    .last_cmd_target_pos
                    .is_some_and(|(lx, ly)| (lx - tx).hypot(ly - ty) < 110.0)
                && now.saturating_sub(mission.last_cmd_tick) < 80;
            let mission_throttle = matches!(
                chosen.mission,
                SquadMission::Scout | SquadMission::ContestBeacon
            ) && fbid == 0
                && !merge_garrison
                && now.saturating_sub(mission.last_cmd_tick) < 55;

            if !hits_shield && !same_focus && !same_spot && !mission_throttle {
                mission.last_cmd_tick = now;
                mission.last_cmd_target_pos = Some((tx, ty));
                mission.last_cmd_focus_id = Some(fbid);
                let msg = if fbid != 0 {
                    ClientMessage::SetSquadTarget {
                        squad: cmd_squad,
                        target_x: tx,
                        target_y: ty,
                        focus_building_id: fbid,
                    }
                } else {
                    ClientMessage::ArmyCommand {
                        squad: cmd_squad,
                        mode: 1,
                        target_x: tx,
                        target_y: ty,
                    }
                };
                actions.push(BotAction::Cmd(msg));
            }
        }

        // Intentional AutoReinforce toggle per mission (ON only when mission wants it, OFF otherwise)
        let cur_reinforce = view.reinforce_squad.is_some();
        if chosen.want_reinforce && !cur_reinforce {
            if let Some(sq) = active_sq {
                actions.push(BotAction::Cmd(ClientMessage::ArmyCommand {
                    squad: sq,
                    mode: 2,
                    target_x: 0.0,
                    target_y: 0.0,
                }));
            }
        } else if !chosen.want_reinforce && cur_reinforce {
            actions.push(BotAction::Cmd(ClientMessage::ArmyCommand {
                squad: 0,
                mode: 2,
                target_x: 0.0,
                target_y: 0.0,
            }));
        }

        actions
    }

    fn is_current_mission_valid(
        &self,
        view: &BotView,
        profile: &BotProfile,
        memory: &HashMap<PlayerId, BotKnownTarget>,
        mission: &SquadMissionState,
        squad_pos: (f32, f32),
        wave_ready: bool,
    ) -> bool {
        let now = view.tick;
        // Local enemy army power near our active squad (sense of fear / tactical retreat)
        let mut local_enemy_pwr = 0.0_f32;
        if !view.live_squads.is_empty() {
            for eu in &view.visible_enemy_units {
                let d2 = (eu.x - squad_pos.0).powi(2) + (eu.y - squad_pos.1).powi(2);
                if d2 <= 320.0 * 320.0 {
                    local_enemy_pwr += match eu.kind {
                        2 => 4.2,
                        1 => 1.35,
                        _ => 1.0,
                    };
                }
            }
        }
        let aggr = profile.ch.aggression;
        let outmatched_ratio = 1.45 + 0.55 * aggr; // 1.45x (cautious) .. 2.00x (berserker)
        // V3: Use active squad power/slots when a combat squad is out (don't count idle garrison at base)
        let has_active_sq = !view.live_squads.is_empty();
        let eff_squad_pwr = if has_active_sq {
            view.active_squad_power.max(1.0)
        } else {
            view.own_combat_power.max(1.0)
        };
        let eff_squad_slots = if has_active_sq {
            view.active_squad_slots
        } else {
            view.own_unit_slots
        };
        let eff_squad_cnt = if has_active_sq {
            view.live_squads.iter().map(|s| s.1).sum::<usize>()
        } else {
            view.own_units_count
        };

        match mission.mission {
            SquadMission::Rally => !wave_ready,
            SquadMission::DefendHome => {
                now < mission.defend_hold_until_tick
                    || mission.recent_dps_pct_per_sec >= 3.0
                    || view.enemy_non_hive_threat_power > view.own_turret_power * 0.60
            }
            SquadMission::ContestBeacon => {
                let Some(a) = view.attractors.iter().find(|a| a.id == mission.target_attractor_id) else {
                    return false;
                };
                // V8: Telegraphing beacon has hp==0; treat as 100% HP so bot retreats if outmatched
                let hp_ratio = if a.telegraph_left_sec > 0.0 {
                    1.0
                } else {
                    (a.hp as f32) / (a.max_hp.max(1) as f32)
                };
                if hp_ratio > 0.25 && local_enemy_pwr > eff_squad_pwr * outmatched_ratio {
                    return false;
                }
                true
            }
            SquadMission::SiegeBase => {
                let tid = mission.target_player_id;
                if tid == 0 || view.target_shield_sec(tid, memory) > 0.0 {
                    return false;
                }
                let Some(kt) = memory.get(&tid) else {
                    return false;
                };
                // Retreat if wave collapsed below character-driven threshold OR outmatched locally while HQ > 25% HP
                let cap = usize::from(view.unit_cap).max(1);
                let hq_ratio = (kt.hq_hp as f32) / (kt.hq_max_hp.max(1) as f32);
                let retreat_pct = (45.0 - 20.0 * aggr).round().clamp(25.0, 45.0) as usize;
                if hq_ratio > 0.25 {
                    if eff_squad_slots * 100 < cap * retreat_pct || eff_squad_cnt < 3 {
                        return false;
                    }
                    if local_enemy_pwr > eff_squad_pwr * outmatched_ratio {
                        return false;
                    }
                }
                true
            }
            SquadMission::RaidHive => {
                let tid = mission.target_player_id;
                if tid == 0 || view.hq_lvl > 2 {
                    return false;
                }
                let Some(kt) = memory.get(&tid) else {
                    return false;
                };
                let hp_ratio = (kt.hq_hp as f32) / (kt.hq_max_hp.max(1) as f32);
                let cap = usize::from(view.unit_cap).max(1);
                let retreat_pct = (45.0 - 20.0 * aggr).round().clamp(25.0, 45.0) as usize;
                if hp_ratio > 0.25 {
                    if eff_squad_slots * 100 < cap * retreat_pct || eff_squad_cnt < 3 {
                        return false;
                    }
                    if local_enemy_pwr > eff_squad_pwr * outmatched_ratio {
                        return false;
                    }
                }
                true
            }
            SquadMission::Scout => {
                if local_enemy_pwr > eff_squad_pwr * outmatched_ratio {
                    return false;
                }
                if let Some((tx, ty)) = mission.target_pos {
                    (squad_pos.0 - tx).hypot(squad_pos.1 - ty) > 170.0 && now < mission.commit_until_tick
                } else {
                    false
                }
            }
        }
    }

    fn eval_mission_defend_home(
        &self,
        view: &BotView,
        profile: &BotProfile,
        mission: &mut SquadMissionState,
        finishing_critical_obj: bool,
    ) -> Option<MissionProposal> {
        if finishing_critical_obj {
            return None;
        }
        // If only a Hive punitive wave is present and our own turrets can handle it, don't pull the army!
        let hive_threat_effective = if view.enemy_hive_threat_power > 0.0
            && view.own_turret_power >= view.enemy_hive_threat_power * 0.85
        {
            0.0
        } else {
            view.enemy_hive_threat_power * 0.8
        };
        let real_threat = view.enemy_non_hive_threat_power + hive_threat_effective;
        let ch = profile.ch;
        let dps_thr = (4.0 - 2.0 * ch.preservation + 1.0 * ch.aggression).clamp(2.0, 5.0);
        let threat_mult = (0.85 - 0.35 * ch.preservation + 0.25 * ch.aggression).clamp(0.45, 1.05);
        let heavy_dmg = mission.recent_dps_pct_per_sec >= dps_thr;
        let perimeter_overwhelmed = real_threat >= 2.0 && real_threat > view.own_turret_power * threat_mult;

        if heavy_dmg || perimeter_overwhelmed {
            mission.defend_hold_until_tick = view.tick + 90; // 4.5s hold
            let has_squad = !view.live_squads.is_empty();
            return Some(MissionProposal {
                mission: SquadMission::DefendHome,
                utility: 1.65,
                target_player_id: 0,
                target_attractor_id: 0,
                target_pos: (view.own_zone.x, view.own_zone.y),
                focus_building_id: 0,
                want_reinforce: false,
                commit_ticks: 90,
                recall_home: has_squad,
            });
        }
        if mission.mission == SquadMission::DefendHome && view.tick < mission.defend_hold_until_tick {
            return Some(MissionProposal {
                mission: SquadMission::DefendHome,
                utility: 1.15,
                target_player_id: 0,
                target_attractor_id: 0,
                target_pos: (view.own_zone.x, view.own_zone.y),
                focus_building_id: 0,
                want_reinforce: false,
                commit_ticks: 40,
                recall_home: false,
            });
        }
        None
    }

    fn eval_mission_contest_beacon(
        &self,
        view: &BotView,
        profile: &BotProfile,
        squad_pos: (f32, f32),
    ) -> Option<MissionProposal> {
        if profile.w_beacon <= 0.1 {
            return None;
        }
        let ring1_r = self.config.world.ring1_radius;
        let ring2_r = self.config.world.ring2_radius;
        let has_ranged = view.own_archers > 0 || view.own_titans > 0;

        let mut best: Option<MissionProposal> = None;
        for a in &view.attractors {
            // Only engage active Beacons or those within <= 15s of finishing 20s telegraph
            if a.telegraph_left_sec > 15.0 {
                continue;
            }
            let a_r = a.x.hypot(a.y);
            let a_ring = Self::ring_for_radius_with(a_r, ring1_r, ring2_r);
            if a_ring > view.hq_lvl + 1 {
                continue;
            }
            let surv = self.pressure_survival(view, a_r, 9.0, ring1_r, ring2_r);
            if surv < profile.ch.min_pressure_survival()
                || (!profile.prefer_border_camp && a_ring < view.hq_lvl && profile.ch.risk_tolerance < 0.70)
            {
                continue;
            }
            let is_telegraph = a.telegraph_left_sec > 0.0;
            let hp_ratio = if is_telegraph {
                1.0
            } else {
                (a.hp as f32) / (a.max_hp.max(1) as f32)
            };
            // On Lv1, don't solo-suicide pure Raiders (-45% dmg) into a full-HP Beacon unless others are fighting there
            if view.hq_lvl == 1 && !has_ranged && hp_ratio > 0.72 {
                let contested = view
                    .red_fog
                    .iter()
                    .any(|&(hx, hy, _)| (hx - a.x).hypot(hy - a.y) <= 450.0)
                    || view
                        .visible_enemy_units
                        .iter()
                        .any(|eu| (eu.x - a.x).hypot(eu.y - a.y) <= 380.0);
                if !contested && view.own_unit_slots < 6 {
                    continue;
                }
            }
            let d = (a.x - squad_pos.0).hypot(a.y - squad_pos.1).min((a.x - view.own_zone.x).hypot(a.y - view.own_zone.y));
            let ring_match = if a_ring == view.hq_lvl {
                1.25
            } else if a_ring > view.hq_lvl {
                0.70
            } else {
                0.90
            };
            let phase_mult = if !is_telegraph && hp_ratio < 0.15 {
                1.85 // High commit weight at < 15% HP -> instant VacuumOrbs on explosion
            } else if !is_telegraph && hp_ratio < 0.50 {
                1.40
            } else if is_telegraph {
                1.15
            } else {
                1.05
            };
            let opp_snipe = if !is_telegraph && hp_ratio < 0.40 {
                1.0 + 0.45 * profile.ch.opportunism
            } else {
                1.0
            };
            let greed_mult = 0.85 + 0.35 * profile.ch.greed;
            let u = ((0.82 * phase_mult * ring_match * surv * opp_snipe * greed_mult)
                / (1.0 + d / 2400.0))
                * profile.w_beacon;
            let focus_bid = if !is_telegraph && hp_ratio < 0.45 {
                a.id
            } else {
                0
            };
            let commit_ticks = if !is_telegraph && hp_ratio < 0.15 { 140 } else { 100 };
            let safe_chord = self.path_stays_in_ring(view, a.x, a.y, ring1_r, ring2_r);
            let prop = MissionProposal {
                mission: SquadMission::ContestBeacon,
                utility: u.clamp(0.2, 1.50),
                target_player_id: 0,
                target_attractor_id: a.id,
                target_pos: (a.x, a.y),
                focus_building_id: focus_bid,
                want_reinforce: profile.uses_reinforce && a_ring >= view.hq_lvl && safe_chord && !is_telegraph,
                commit_ticks,
                recall_home: false,
            };
            if best.is_none_or(|b| prop.utility > b.utility) {
                best = Some(prop);
            }
        }
        best
    }

    fn eval_mission_siege_base(
        &self,
        view: &BotView,
        profile: &BotProfile,
        memory: &HashMap<PlayerId, BotKnownTarget>,
        squad_pos: (f32, f32),
        mission: &SquadMissionState,
    ) -> Option<MissionProposal> {
        let ring1_r = self.config.world.ring1_radius;
        let ring2_r = self.config.world.ring2_radius;
        let border_r = match view.hq_lvl {
            0 | 1 => 0.0,
            2 => ring1_r,
            _ => ring2_r,
        };

        let mut mem_ids: Vec<PlayerId> = memory.keys().copied().collect();
        mem_ids.sort_unstable();

        let mut best: Option<MissionProposal> = None;
        for tid in mem_ids {
            let Some(kt) = memory.get(&tid) else {
                continue;
            };
            if kt.is_hive {
                continue;
            }
            // MANDATORY SHIELD FILTER: never target a base with an active shield!
            if view.target_shield_sec(tid, memory) > 0.0 {
                continue;
            }
            let tr = kt.x.hypot(kt.y);
            let surv = self.pressure_survival(view, tr, 8.0, ring1_r, ring2_r);
            let min_surv = profile.ch.min_pressure_survival();
            if surv < min_surv
                || (border_r > 0.0 && tr < border_r - profile.ch.radiation_recall_depth())
            {
                continue;
            }
            let def = kt.turret_power + kt.defending_unit_power * 1.1 + ((kt.hq_hp as f32) / 700.0).max(0.75);
            let squad_pwr = if !view.live_squads.is_empty() && view.reinforce_squad.is_none() {
                view.active_squad_power.max(if view.garrison_count >= 4 {
                    view.own_combat_power
                } else {
                    view.active_squad_power
                })
            } else {
                view.own_combat_power
            };
            let effective_power = squad_pwr * surv;
            let win_ratio = effective_power / def;
            if win_ratio < profile.ch.min_win_ratio() {
                continue;
            }
            let d = (kt.x - squad_pos.0).hypot(kt.y - squad_pos.1).min((kt.x - view.own_zone.x).hypot(kt.y - view.own_zone.y));
            let hp_ratio = (kt.hq_hp as f32) / (kt.hq_max_hp.max(1) as f32);
            let finish = if hp_ratio < 0.55 { 1.45 } else { 1.0 };
            let opp_bonus = if hp_ratio < 0.75 {
                1.0 + 0.45 * profile.ch.opportunism
            } else {
                1.0
            };
            let naked_bonus = if kt.turret_power < 0.5 || kt.defending_unit_power < 0.5 {
                1.0 + 0.35 * profile.ch.opportunism
            } else {
                1.0
            };

            let u = ((0.68 * finish * opp_bonus * naked_bonus * win_ratio.min(2.0) * 0.52)
                / (1.0 + d / 1500.0))
                * profile.w_attack;

            // Keep existing focused module if still alive (unless HQ is low < 35% and ready to finish!)
            let raider_heavy = view.own_raiders > view.own_archers + view.own_titans;
            let finish_hq_now = hp_ratio < 0.35;
            let keep_focus = if finish_hq_now {
                None
            } else {
                mission
                    .last_cmd_focus_id
                    .filter(|&fid| fid != 0)
                    .and_then(|fid| {
                        view.visible_enemy_buildings
                            .iter()
                            .find(|b| b.0 == fid && b.1 == tid)
                            .copied()
                    })
            };
            let chosen_b = keep_focus.or_else(|| {
                view.visible_enemy_buildings
                    .iter()
                    .filter(|b| b.1 == tid)
                    .min_by_key(|b| {
                        let prio = if finish_hq_now && b.2 == 0 {
                            0_u8
                        } else if profile.prefer_node_snipe {
                            // NodeSniper: match target module to current army (Raiders -> Generators +70%, Archers/Titans -> Nodes for BFS cascade)
                            if raider_heavy {
                                match b.2 {
                                    1 => 1_u8,
                                    5 => 2,
                                    3 => 3,
                                    6 => 4,
                                    0 => 5,
                                    _ => 6,
                                }
                            } else {
                                match b.2 {
                                    5 => 1_u8,
                                    1 => 2,
                                    3 => 3,
                                    6 => 4,
                                    0 => 5,
                                    _ => 6,
                                }
                            }
                        } else {
                            // Assault profiles: Factories -> Engines -> Turrets -> Nodes -> HQ
                            match b.2 {
                                3 => 1_u8,
                                6 => 2,
                                2 => 3,
                                5 => 4,
                                0 => 5,
                                _ => 6,
                            }
                        };
                        let dist_i = ((b.3 - squad_pos.0).hypot(b.4 - squad_pos.1) as u32) / 40;
                        (prio, dist_i)
                    })
                    .copied()
            });

            // Complex D9: decide between hard `focus_building_id` vs ground attack order using `surgical_focus`
            // combined with target HQ HP, exposed priority modules, and enemy defender pressure (with hysteresis).
            let defender_pressure = (kt.defending_unit_power / view.own_combat_power.max(1.0)).clamp(0.0, 1.5);
            let low_hq_bonus = if finish_hq_now { 0.40 } else { 0.0 };
            let exposed_mod_bonus = if chosen_b.is_some_and(|b| matches!(b.2, 1 | 3 | 5)) {
                0.20
            } else {
                0.0
            };
            let focus_score = profile.ch.surgical_focus + low_hq_bonus + exposed_mod_bonus
                - 0.55 * defender_pressure;
            let was_hard_focus = mission.last_cmd_focus_id.is_some_and(|fid| fid != 0);
            let focus_thr = if was_hard_focus { 0.53 } else { 0.60 };
            let use_hard_focus = focus_score >= focus_thr;

            let (fx, fy, fbid) = chosen_b
                .map(|(bid, _, _, bx, by, _)| (bx, by, if use_hard_focus { bid } else { 0 }))
                .unwrap_or((kt.x, kt.y, 0));

            let safe_ring = (border_r <= 0.0 || tr >= border_r)
                && self.path_stays_in_ring(view, fx, fy, ring1_r, ring2_r);
            let prop = MissionProposal {
                mission: SquadMission::SiegeBase,
                utility: u.clamp(0.2, 1.30),
                target_player_id: tid,
                target_attractor_id: 0,
                target_pos: (fx, fy),
                focus_building_id: fbid,
                want_reinforce: profile.uses_reinforce && safe_ring,
                commit_ticks: 120, // 6s commit
                recall_home: false,
            };
            if best.is_none_or(|b| prop.utility > b.utility) {
                best = Some(prop);
            }
        }
        best
    }

    fn eval_mission_raid_hive(
        &self,
        view: &BotView,
        profile: &BotProfile,
        memory: &HashMap<PlayerId, BotKnownTarget>,
        squad_pos: (f32, f32),
    ) -> Option<MissionProposal> {
        if view.hq_lvl > 2 || profile.w_hive <= 0.1 {
            return None;
        }
        let mut mem_ids: Vec<PlayerId> = memory.keys().copied().collect();
        mem_ids.sort_unstable();

        let squad_pwr = if !view.live_squads.is_empty() && view.reinforce_squad.is_none() {
            view.active_squad_power.max(if view.garrison_count >= 4 {
                view.own_combat_power
            } else {
                view.active_squad_power
            })
        } else {
            view.own_combat_power
        };

        let mut best: Option<MissionProposal> = None;
        for tid in mem_ids {
            let Some(kt) = memory.get(&tid) else {
                continue;
            };
            if !kt.is_hive {
                continue;
            }
            let d = (kt.x - squad_pos.0)
                .hypot(kt.y - squad_pos.1)
                .min((kt.x - view.own_zone.x).hypot(kt.y - view.own_zone.y));
            if d > 1600.0 {
                continue;
            }
            let hp_ratio = (kt.hq_hp as f32) / (kt.hq_max_hp.max(1) as f32);
            let contested = view
                .red_fog
                .iter()
                .any(|&(hx, hy, _)| (hx - kt.x).hypot(hy - kt.y) <= 420.0);

            // W8: Fair strength evaluation (same principle as SiegeBase, no unit-type crutches).
            // Solo assault requires matching Hive defense; group assault (contested/damaged) lowers threshold.
            let hive_def = kt.turret_power.max(8.0)
                + kt.defending_unit_power.max(6.0) * 1.05
                + ((kt.hq_hp as f32) / 900.0).max(0.8);
            let win_ratio = squad_pwr / hive_def;
            let req_ratio = if contested || hp_ratio < 0.70 {
                (profile.ch.min_win_ratio() * 0.65).max(0.45)
            } else {
                profile.ch.min_win_ratio()
            };
            if win_ratio < req_ratio {
                continue;
            }

            // Focus nearest Hive Turret first, then Hive HQ / Generators
            let focus_b = view
                .visible_enemy_buildings
                .iter()
                .filter(|b| b.1 == tid)
                .min_by_key(|b| {
                    let prio = match b.2 {
                        2 => 0_u8,
                        0 => 1,
                        1 => 2,
                        3 => 3,
                        _ => 4,
                    };
                    let dist_i = ((b.3 - squad_pos.0).hypot(b.4 - squad_pos.1) as u32) / 30;
                    (prio, dist_i)
                })
                .copied();
            let (fx, fy, fbid) = focus_b
                .map(|(bid, _, _, bx, by, _)| (bx, by, bid))
                .unwrap_or((kt.x, kt.y, 0));

            let dmg_bonus = if hp_ratio < 0.70 {
                1.35
            } else if contested {
                1.20
            } else {
                1.0
            };
            let u = ((0.82 * dmg_bonus * win_ratio.min(1.8) * 0.65) / (1.0 + d / 1400.0))
                * profile.w_hive;
            let prop = MissionProposal {
                mission: SquadMission::RaidHive,
                utility: u.clamp(0.25, 1.30),
                target_player_id: tid,
                target_attractor_id: 0,
                target_pos: (fx, fy),
                focus_building_id: fbid,
                want_reinforce: profile.uses_reinforce,
                commit_ticks: 120,
                recall_home: false,
            };
            if best.is_none_or(|b| prop.utility > b.utility) {
                best = Some(prop);
            }
        }
        best
    }

    fn eval_mission_scout(
        &self,
        view: &BotView,
        profile: &BotProfile,
        mission: &SquadMissionState,
        squad_pos: (f32, f32),
        scout_ang: &mut f32,
    ) -> Option<MissionProposal> {
        if profile.w_scout <= 0.05 {
            return None;
        }
        // If already mid-scout and not yet arrived, keep current scout waypoint without jumping!
        if mission.mission == SquadMission::Scout && view.tick < mission.commit_until_tick {
            if let Some((tx, ty)) = mission.target_pos {
                if (squad_pos.0 - tx).hypot(squad_pos.1 - ty) > 170.0 {
                    return Some(MissionProposal {
                        mission: SquadMission::Scout,
                        utility: 0.48 * profile.w_scout.min(1.2),
                        target_player_id: 0,
                        target_attractor_id: 0,
                        target_pos: (tx, ty),
                        focus_building_id: 0,
                        want_reinforce: false,
                        commit_ticks: 200,
                        recall_home: false,
                    });
                }
            }
        }

        let ring1_r = self.config.world.ring1_radius;
        let ring2_r = self.config.world.ring2_radius;
        let min_scout_r = if profile.prefer_border_camp || view.hq_lvl <= 1 {
            0.0
        } else if view.hq_lvl == 2 {
            ring1_r + 20.0
        } else {
            ring2_r + 20.0
        };
        let max_scout_r = match view.hq_lvl {
            0 | 1 => ring1_r - 120.0,
            2 => ring2_r - 120.0,
            _ => self.config.world.map_radius - 200.0,
        };

        let min_surv = profile.ch.min_pressure_survival();
        let in_own_ring = |x: f32, y: f32| {
            let r = x.hypot(y);
            r >= min_scout_r
                && r <= max_scout_r + 300.0
                && self.pressure_survival(view, r, 4.0, ring1_r, ring2_r) >= min_surv
        };

        // Priority: fresh Combat Heat -> Top-3 in own ring -> next unvisited sector in own ring
        let mut is_red_fog_target = false;
        let target = if let Some(&(hx, hy, _)) = view
            .red_fog
            .iter()
            .find(|&&(x, y, _)| in_own_ring(x, y) && !self.point_inside_shielded_zone(view, x, y))
        {
            is_red_fog_target = true;
            (hx, hy)
        } else if let Some(&(_, tx, ty)) = view
            .top3_positions
            .iter()
            .find(|&&(_, x, y)| in_own_ring(x, y) && !self.point_inside_shielded_zone(view, x, y))
        {
            (tx, ty)
        } else {
            let r = self
                .equilibrium_radius(view.own_zone.player_id)
                .clamp(min_scout_r.max(320.0), max_scout_r.max(400.0));
            let mut chosen = (0.0_f32, 0.0_f32);
            for _ in 0..4 {
                *scout_ang = (*scout_ang + 1.15).rem_euclid(TAU);
                let cand = (scout_ang.cos() * r, scout_ang.sin() * r);
                chosen = cand;
                if !self.point_inside_shielded_zone(view, cand.0, cand.1) {
                    break;
                }
            }
            chosen
        };

        let opp_fog_mult = if is_red_fog_target {
            1.0 + 0.25 * profile.ch.opportunism
        } else {
            1.0
        };
        Some(MissionProposal {
            mission: SquadMission::Scout,
            utility: (0.46 * profile.w_scout * opp_fog_mult).clamp(0.30, 0.72),
            target_player_id: 0,
            target_attractor_id: 0,
            target_pos: target,
            focus_building_id: 0,
            want_reinforce: false,
            commit_ticks: 200, // 10s steady commit
            recall_home: false,
        })
    }

    fn pressure_survival(&self, view: &BotView, tr: f32, combat_sec: f32, ring1_r: f32, ring2_r: f32) -> f32 {
        let border_r = match view.hq_lvl {
            0 | 1 => 0.0,
            2 => ring1_r,
            _ => ring2_r,
        };
        if border_r <= 0.0 || tr >= border_r {
            return 1.0;
        }
        let target_ring = Self::ring_for_radius_with(tr, ring1_r, ring2_r);
        let diff = view.hq_lvl.saturating_sub(target_ring);
        if diff == 0 {
            return 1.0;
        }
        let speed_mult =
            (1.0 - self.config.world.cross_ring_drone_speed_step * f32::from(diff)).max(0.50);
        let dps_pct = self.config.world.cross_ring_drone_dps_per_tier * f32::from(diff);
        let depth = border_r - tr;
        let est_sec = (depth / (210.0 * speed_mult)) + combat_sec;
        (1.0 - (est_sec * dps_pct).clamp(0.0, 0.96)).max(0.04)
    }

    /// Checks whether a point lies inside any visible shielded enemy zone barrier.
    fn point_inside_shielded_zone(&self, view: &BotView, tx: f32, ty: f32) -> bool {
        view.visible_zones.iter().any(|&(_, ox, oy, or, is_hive, shield_sec)| {
            if is_hive || shield_sec <= 0.0 {
                return false;
            }
            let r = or + 44.0;
            (tx - ox).powi(2) + (ty - oy).powi(2) <= r * r
        })
    }

    /// Checks whether the straight-line chord from own base to `(tx, ty)` stays outside forbidden lower rings
    /// (prevents AutoReinforce streams from dying to cross-ring pressure fields).
    fn path_stays_in_ring(&self, view: &BotView, tx: f32, ty: f32, ring1_r: f32, ring2_r: f32) -> bool {
        let border_r = match view.hq_lvl {
            0 | 1 => return true,
            2 => ring1_r,
            _ => ring2_r,
        };
        let (ax, ay) = (view.own_zone.x, view.own_zone.y);
        let dx = tx - ax;
        let dy = ty - ay;
        let len2 = dx * dx + dy * dy;
        if len2 < 1.0 {
            return ax.hypot(ay) >= border_r;
        }
        let t = (-(ax * dx + ay * dy) / len2).clamp(0.0, 1.0);
        let cx = ax + dx * t;
        let cy = ay + dy * t;
        cx.hypot(cy) >= border_r - 20.0
    }

    /// Checks teleport clearance strictly against zones & nodes visible in `BotView`
    /// plus own Nodes against the inner ring border (matches `cmd_teleport_zone` UI validation).
    fn bot_tp_point_clear(&self, view: &BotView, tx: f32, ty: f32) -> bool {
        let clear = self.config.world.teleport_zone_clearance + 8.0;
        for &(_, ox, oy, or, _, _) in &view.visible_zones {
            let min_d = view.own_zone.radius + or + clear;
            if (tx - ox).powi(2) + (ty - oy).powi(2) < min_d * min_d {
                return false;
            }
        }
        let ext_r = self.beacon_ext_radius();
        let node_clear = self.config.world.teleport_node_clearance + 8.0;
        let min_node_d = view.own_zone.radius + ext_r + node_clear;
        let min_node_d2 = min_node_d * min_node_d;
        for &(_, _, bkind, bx, by, _) in &view.visible_enemy_buildings {
            if bkind == 5 && (tx - bx).powi(2) + (ty - by).powi(2) < min_node_d2 {
                return false;
            }
        }
        if view.hq_lvl >= 2 {
            let ring_border = if view.hq_lvl == 2 {
                self.config.world.ring1_radius
            } else {
                self.config.world.ring2_radius
            };
            let own_node_min_r = ring_border + ext_r + 20.0;
            let own_node_min_r2 = own_node_min_r * own_node_min_r;
            for b in &view.own_buildings {
                if b.kind == 5 {
                    let nx = tx + b.rel_x;
                    let ny = ty + b.rel_y;
                    if nx * nx + ny * ny < own_node_min_r2 {
                        return false;
                    }
                }
            }
        }
        true
    }
}
