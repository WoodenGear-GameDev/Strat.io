use std::collections::HashMap;
use std::f32::consts::TAU;

use rand::Rng;

use crate::metrics::BotProfileId;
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

        // Slot 1: BaseController (up to 2 prioritized actions)
        let base_actions = self.plan_base_controller(pid, profile, view, &budget, memory, mission);
        // Slot 2: SquadMissionController (up to 2 prioritized actions: primary order + reinforce toggle)
        let squad_actions = self.plan_squad_mission_controller(profile, view, memory, mission, scout_ang);

        let mut cmds_left: u8 = 2;
        let mut base_idx = 0_usize;
        let mut squad_idx = 0_usize;

        // Round 1: 1 command for BaseController (Slot 1)
        while base_idx < base_actions.len() && cmds_left > 1 {
            if self.exec_bot_action(pid, view, &base_actions[base_idx]) {
                cmds_left -= 1;
                base_idx += 1;
                break;
            }
            base_idx += 1;
        }

        // Round 2: 1 command for SquadMissionController (Slot 2)
        while squad_idx < squad_actions.len() && cmds_left > 0 {
            if self.exec_bot_action(pid, view, &squad_actions[squad_idx]) {
                cmds_left -= 1;
                squad_idx += 1;
                break;
            }
            squad_idx += 1;
        }

        // Round 3: leftover slot goes to whichever contour still has pending work (still <= 2 total)
        while base_idx < base_actions.len() && cmds_left > 0 {
            if self.exec_bot_action(pid, view, &base_actions[base_idx]) {
                cmds_left -= 1;
            }
            base_idx += 1;
        }
        while squad_idx < squad_actions.len() && cmds_left > 0 {
            if self.exec_bot_action(pid, view, &squad_actions[squad_idx]) {
                cmds_left -= 1;
            }
            squad_idx += 1;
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
        mission.orb_sweep_until_tick = 0;
        mission.watched_kill_target = None;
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

        // 1. Emergency DefensiveEscapeTP with short 0.4-0.6s reflex reaction delay
        if !view.pending_teleport {
            if mission.pending_tp_kind == 2 {
                if view.tick >= mission.pending_tp_fire_tick {
                    let (tx, ty) = mission.pending_tp_pos;
                    mission.pending_tp_kind = 0;
                    if self.is_escape_tp_spot_valid(pid, view, tx, ty) {
                        actions.push(BotAction::EscapeTp(tx, ty));
                    }
                }
                return actions;
            }
            if let Some((tx, ty)) = self.eval_escape_tp(pid, view, profile, budget, memory, mission) {
                mission.pending_tp_kind = 2;
                mission.pending_tp_target_id = 0;
                mission.pending_tp_pos = (tx, ty);
                mission.pending_tp_fire_tick = view.tick + self.rng.gen_range(8..=12);
                return actions; // Reserve energy during reflex preparation
            }
        }

        // 2. Barrack pause/unpause or unit type config (fast unpause on Lv1, early Archers on Lv2 barrack)
        if let Some(pause_cmd) = budget.pick_barrack_pause_cmd(view, profile) {
            actions.push(BotAction::Cmd(pause_cmd));
        } else if let Some(cfg_cmd) = Self::pick_barrack_unit_config_cmd(view, profile) {
            actions.push(BotAction::Cmd(cfg_cmd));
        } else if let Some(t_cmd) = Self::pick_turret_mode_cmd(view, profile) {
            actions.push(BotAction::Cmd(t_cmd));
        }

        // 3. StagePolicy build / upgrade (HQ Lv2/3 -> Phase-gated economy, early Lv2 Barrack, Engines, Nodes)
        if let Some(cmd) = self.eval_stage_policy_build_or_upgrade(pid, view, profile, budget) {
            actions.push(BotAction::Cmd(cmd));
        }

        // 4. PointRepair (gradual max_hp/10s awareness: never burn energy on doomed normal modules under focus)
        if let Some(cmd) = self.eval_point_repair(view, profile, budget, mission) {
            actions.push(BotAction::Cmd(cmd));
        }

        // 5. BaseFocus, Titan kiting, Base Orb Vacuuming (Engines), Beacon cruise, unshielded pursuit
        if let Some(cmd) = self.eval_base_focus_and_move(view, profile, memory) {
            actions.push(BotAction::Cmd(cmd));
        }

        // 6. OffensiveBaseDrop with AimingTeleport phase (1.2-2.0s), human scatter (45-70 px), 20-30s cadence
        if !view.pending_teleport && profile.w_base_drop > 0.05 {
            let hq_ratio = (view.hq_hp as f32) / (view.hq_max_hp.max(1) as f32);
            if mission.pending_tp_kind == 1 {
                let under_heavy_fire = mission.recent_dps_pct_per_sec >= 4.0
                    || hq_ratio < 0.75
                    || view.enemy_non_hive_threat_power > view.own_turret_power * 0.85;
                let tid = mission.pending_tp_target_id;
                let (old_ex, old_ey) = mission.pending_tp_enemy_pos;
                let target_ok = if tid == 0 {
                    true
                } else if let Some(&(_, ex, ey, _, is_hive, shield_sec)) =
                    view.visible_zones.iter().find(|&&(z, _, _, _, _, _)| z == tid)
                {
                    !is_hive && shield_sec <= 0.5 && (ex - old_ex).hypot(ey - old_ey) <= 180.0
                } else if let Some(kt) = memory.get(&tid) {
                    !kt.is_hive
                        && view.target_shield_sec(tid, memory) <= 0.5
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
                    mission.next_offensive_tp_tick = view.tick + self.rng.gen_range(400..=600);
                    actions.push(BotAction::OffensiveTp(tx, ty));
                }
            } else if mission.pending_tp_kind == 0 && view.tick >= mission.next_offensive_tp_tick {
                let busy_with_orbs = matches!(mission.mission, SquadMission::VacuumOrbs)
                    || view.tick < mission.orb_sweep_until_tick;
                let squad_dist = view
                    .live_squads
                    .first()
                    .map(|&(_, _, sx, sy)| (sx - view.own_zone.x).hypot(sy - view.own_zone.y))
                    .unwrap_or(0.0);
                let busy_with_distant_fight = !profile.scout_barrack_only
                    && matches!(
                        mission.mission,
                        SquadMission::SiegeBase | SquadMission::RaidHive | SquadMission::ContestBeacon
                    )
                    && !view.live_squads.is_empty()
                    && squad_dist > 380.0;
                if !busy_with_orbs
                    && !busy_with_distant_fight
                    && mission.recent_dps_pct_per_sec < 3.5
                    && hq_ratio >= 0.80
                {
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
                // Lv2: 50/50 Autocannon vs Plasma, leaning by visible enemy mix
                let plasma_target = if vis_archers > vis_raiders + 2 {
                    (total * 2 + 2) / 3
                } else if vis_raiders > vis_archers + 2 {
                    total / 3
                } else {
                    (total + 1) / 2
                };
                if counts[1] < plasma_target {
                    1
                } else if counts[1] > plasma_target {
                    0
                } else {
                    cur_mode
                }
            } else {
                // Lv3
                let (siege_target, plasma_target) = if profile.scout_barrack_only {
                    // TurretDropper: ~65% Siege, ~35% Auto/Plasma
                    let s = ((total * 65 + 50) / 100).max(1);
                    let rem = total.saturating_sub(s);
                    let p = if vis_archers > vis_raiders { (rem + 1) / 2 } else { rem / 2 };
                    (s, p)
                } else {
                    // Balanced profiles: ~30% Auto, ~35% Plasma, ~35% Siege
                    let s = if vis_titans > 0 {
                        ((total * 45 + 50) / 100).max(1)
                    } else {
                        ((total * 35 + 50) / 100).max(1)
                    };
                    let p = if vis_archers > vis_raiders + 2 {
                        ((total * 45 + 50) / 100).min(total.saturating_sub(s))
                    } else {
                        ((total * 35 + 50) / 100).min(total.saturating_sub(s))
                    };
                    (s, p)
                };
                if counts[2] < siege_target {
                    2
                } else if counts[1] < plasma_target {
                    1
                } else if counts[2] > siege_target && cur_mode == 2 {
                    if counts[1] < plasma_target { 1 } else { 0 }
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
        // 1. Always upgrade HQ immediately when Essence & Energy allow (160 -> Lv2, 360 -> Lv3)
        if view.hq_id != 0 && view.hq_lvl < 3 && view.own_buildings.len() >= 2 {
            if let Some((e_cost, t_cost)) = self.building_upgrade_cost(0, view.hq_lvl) {
                if view.energy >= e_cost && view.trophies >= t_cost {
                    return Some(ClientMessage::UpgradeBuilding {
                        building_id: view.hq_id,
                    });
                }
            }
        }

        let _ = self.ensure_base_grid(pid);
        let (free_hexes, free_rhombuses) = self
            .base_grid_cache
            .get(&pid)
            .map(|c| (c.free_hexes.len(), c.free_rhombuses.len()))
            .unwrap_or((0, 0));

        // Spendable budget: hungry start on Lv1 uses full energy when OOC
        let avail_e = if view.hq_lvl <= 1 && !view.in_combat {
            view.energy
        } else if view.own_buildings.len() < 7 && !view.in_combat {
            view.energy
        } else {
            budget.spendable
        };

        let lv1_gen_limit = self.config.pve.hive_greedy_lv1_gen_limit.max(3);
        let has_lv2_barrack = view.own_buildings.iter().any(|b| b.kind == 3 && b.level >= 2);
        let combat_total = view.turrets + view.barracks;

        // Phase-aware generator cap:
        // - Phase 1 (HQ Lv1): Tempo/army profiles strictly cap at <= 3 gens.
        //   Defensive profiles (GreedyTurtle, TurretDropper) start at <= 3 gens and only add 4th+
        //   AFTER sufficient turret defense is built (>= 3 turrets, or >= 2 turrets + Lv2 barrack for Turtle).
        // - Phase 2/3 (HQ Lv2+): full profile target_gens_per_hq * hq_lvl.
        let target_gens = if view.hq_lvl <= 1 {
            if profile.allow_lv1_greedy_gens {
                let defended_for_hive = view.turrets >= 3
                    && (profile.id != BotProfileId::GreedyTurtle || has_lv2_barrack);
                if defended_for_hive {
                    // Cap at 4 gens on Lv1 so defensive profiles test holding Hive waves without stalling Lv2
                    (lv1_gen_limit + 1).min(profile.target_gens_per_hq)
                } else {
                    lv1_gen_limit
                }
            } else {
                lv1_gen_limit
            }
        } else {
            usize::from(view.hq_lvl) * profile.target_gens_per_hq
        };

        // Phase-aware Engine policy:
        // - Phase 1 (HQ Lv1): STRICT MORATORIUM — 0 Engines, save all Essence for HQ Lv2 (160).
        // - Phase 2 (HQ Lv2): 1st Engine allowed for mobile profiles ONLY if trophies < 240.0 (else push HQ Lv3).
        // - Phase 3 (HQ Lv3): full profile Engine target.
        let target_engines = match view.hq_lvl {
            0 | 1 => 0,
            2 => {
                if view.trophies < 240.0 {
                    profile.target_engines_lv12.min(1)
                } else {
                    0
                }
            }
            _ => match profile.id {
                BotProfileId::TempoHybrid => {
                    if view.nodes >= 1 { 2 } else { 1 }
                }
                _ => profile.target_engines_lv3,
            },
        };

        let engine_t_cost = self.engine_trophy_cost(view.engines as i32);
        let node_t_cost = self.node_trophy_cost(view.nodes as i32);
        let next_hq_t_cost = if view.hq_lvl < 3 {
            self.building_upgrade_cost(0, view.hq_lvl)
                .map(|(_, t)| t)
                .unwrap_or(0.0)
        } else {
            0.0
        };

        // Early Archer unlock (Barrack Lv2 on HQ Lv1): ALL profiles (including TurretDropper)
        // prioritize upgrading their 1st barrack to Lv2 so they have 265 px Archers for Beacons & Hives.
        if !has_lv2_barrack && view.barracks >= 1 && view.gens >= lv1_gen_limit.min(3) {
            let ready_for_archer_upg = if profile.scout_barrack_only {
                view.turrets >= 1
            } else {
                true
            };
            if ready_for_archer_upg {
                if let Some(b) = view.own_buildings.iter().find(|b| b.kind == 3 && b.level == 1) {
                    if let Some((e_cost, t_cost)) = self.building_upgrade_cost(3, 1) {
                        if avail_e >= e_cost && view.trophies >= t_cost {
                            return Some(ClientMessage::UpgradeBuilding { building_id: b.id });
                        }
                        // At HQ Lv1, save energy for Barrack Lv2 once we have 3 gens + 1-2 combat modules (unless under attack)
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

        let want_turret = profile.turret_share > 0.0
            && (profile.barrack_share <= 0.0
                || (combat_total == 0 && profile.turret_share >= 0.5)
                || (view.turrets as f32) < (combat_total as f32 + 1.0) * profile.turret_share);
        let want_barrack = profile.barrack_share > 0.0 && !want_turret;

        let hybrid_ring3_nodes =
            profile.id == BotProfileId::TempoHybrid && view.nodes < profile.desired_nodes;
        let dropper_needs_engines = profile.id == BotProfileId::TurretDropper
            && view.hq_lvl >= 3
            && (view.engines < target_engines
                || view.own_buildings.iter().any(|b| b.kind == 6 && b.level < 3));
        let reserve_hex_for_dropper_lv3_engine = profile.id == BotProfileId::TurretDropper
            && view.hq_lvl >= 2
            && view.engines < 2
            && view.turrets >= 8
            && free_hexes <= 1;
        let reserve_last_hex_for_node = view.hq_lvl >= 3
            && view.nodes < profile.desired_nodes
            && !dropper_needs_engines
            && (free_hexes == 1 || (hybrid_ring3_nodes && free_hexes <= 3))
            && view.trophies >= node_t_cost * if hybrid_ring3_nodes { 0.50 } else { 0.60 };

        let build_kind_cand: Option<(u8, f32)> = if view.gens < lv1_gen_limit.min(3) && free_rhombuses > 0 {
            // Safe 3-generator opener for every profile
            Some((1, 0.90))
        } else if profile.scout_barrack_only && view.barracks == 0 && free_hexes > 0 {
            // TurretDropper always builds 1 barrack early (to upgrade to Lv2 Archers)
            Some((3, 0.88))
        } else if combat_total == 0 && free_hexes > 0 {
            Some((if profile.turret_share >= 0.5 { 2 } else { 3 }, 0.87))
        } else if view.hq_lvl >= 2
            && view.engines < target_engines
            && free_hexes > 0
            && (combat_total >= 2 || (profile.scout_barrack_only && combat_total >= 1))
            && view.trophies >= engine_t_cost
        {
            Some((
                6,
                if profile.scout_barrack_only {
                    0.91
                } else if profile.id == BotProfileId::TempoHybrid {
                    0.83
                } else {
                    0.80
                },
            ))
        } else if view.hq_lvl >= 3
            && free_hexes > 0
            && view.nodes < profile.desired_nodes
            && !dropper_needs_engines
            && view.trophies >= node_t_cost
            && (free_hexes <= 3
                || (hybrid_ring3_nodes && (free_hexes <= 8 || view.own_buildings.len() >= 6))
                || (view.nodes == 0 && view.own_buildings.len() >= 10))
        {
            Some((
                5,
                if hybrid_ring3_nodes {
                    0.95
                } else if free_hexes <= 2 {
                    0.92
                } else {
                    0.88
                },
            ))
        } else if reserve_last_hex_for_node || reserve_hex_for_dropper_lv3_engine {
            None
        } else if view.gens < target_gens && free_rhombuses > 0 && (free_hexes >= 2 || combat_total >= 2) {
            Some((1, 0.76))
        } else if free_hexes > 0 {
            if want_turret {
                Some((2, 0.79))
            } else if want_barrack {
                Some((3, 0.79))
            } else {
                None
            }
        } else if view.gens < target_gens && free_rhombuses > 0 {
            Some((1, 0.62))
        } else {
            None
        };

        let mut best_build: Option<(f32, u8)> = None;
        if let Some((bk, score)) = build_kind_cand {
            let e_cost = self.building_build_cost(bk);
            let t_cost = if bk == 5 {
                node_t_cost
            } else if bk == 6 {
                engine_t_cost
            } else {
                0.0
            };
            if avail_e >= e_cost && view.trophies >= t_cost {
                best_build = Some((score, bk));
            }
        }

        // Best upgrade candidate
        let max_allowed = view.hq_lvl.saturating_add(1).min(3);
        let mut best_upg: Option<(f32, u32)> = None;
        for b in &view.own_buildings {
            if b.kind == 0 || b.level >= max_allowed {
                continue;
            }
            // TurretDropper upgrades its 1 barrack to Lv2 (for Archers), never Lv3
            if profile.scout_barrack_only && b.kind == 3 && b.level >= 2 {
                continue;
            }
            let Some((e_cost, t_cost)) = self.building_upgrade_cost(b.kind, b.level) else {
                continue;
            };
            if avail_e < e_cost || view.trophies < t_cost {
                continue;
            }
            // Essence moratorium on Engine upgrades before HQ Lv3
            if b.kind == 6 && next_hq_t_cost > 0.0 {
                if view.hq_lvl < 2 || b.level >= 2 || view.trophies >= 240.0 {
                    continue;
                }
            }
            let score = match b.kind {
                3 => {
                    if b.level == 1 {
                        0.89 // High priority for Lv2 Barracks (Archers)
                    } else {
                        0.78
                    }
                }
                2 => if view.in_combat { 0.85 } else { 0.78 },
                6 => if profile.scout_barrack_only {
                    0.90
                } else if profile.id == BotProfileId::TempoHybrid {
                    0.80
                } else {
                    0.72
                },
                1 => if !view.in_combat { 0.75 } else { 0.56 },
                5 => if b.level == 1 { 0.74 } else { 0.66 },
                _ => 0.4,
            };
            if best_upg.is_none_or(|(bs, _)| score > bs) {
                best_upg = Some((score, b.id));
            }
        }

        match (best_upg, best_build) {
            (Some((us, bid)), Some((bs, _))) if us >= bs => {
                Some(ClientMessage::UpgradeBuilding { building_id: bid })
            }
            (_, Some((_, bk))) => self.solve_hex_slot(pid, bk, view, profile).map(|(rx, ry)| {
                ClientMessage::Build {
                    building_kind: bk,
                    rel_x: rx,
                    rel_y: ry,
                }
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
        if profile.w_repair <= 0.05 {
            return None;
        }
        let per_hp = self.config.world.repair_energy_per_hp.max(0.01);
        let in_fight = view.in_combat || view.enemy_threat_power > 0.5;
        let heavy_dps = mission.recent_dps_pct_per_sec >= 2.5;
        let winning_trade = view.own_turret_power + view.defending_unit_power >= view.enemy_threat_power * 1.05;

        if budget.spendable < per_hp * 55.0 {
            return None;
        }

        let mut best: Option<(f32, u32)> = None;
        for b in &view.own_buildings {
            if b.hp >= b.max_hp || b.repairing {
                continue;
            }
            // Gradual repair (max_hp / 10s, 0.35 E/HP):
            // Never waste energy repairing normal modules when incoming DPS > heal rate.
            if in_fight {
                let is_key = b.kind == 0 || b.kind == 5 || (b.kind == 2 && winning_trade && !heavy_dps);
                if !is_key {
                    continue;
                }
                if heavy_dps && b.kind != 0 && b.kind != 5 {
                    continue;
                }
            }
            let ratio = (b.hp as f32) / (b.max_hp.max(1) as f32);
            let thr = if in_fight { 0.68 } else { 0.78 };
            if ratio > thr {
                continue;
            }
            // Check we can afford at least half of the missing HP repair
            let missing_hp = (b.max_hp - b.hp) as f32;
            if budget.spendable < missing_hp * per_hp * 0.45 && b.kind != 0 {
                continue;
            }
            let prio = match b.kind {
                0 => (1.0 - ratio) * 1.20,
                5 => (1.0 - ratio) * 0.95,
                2 => (1.0 - ratio) * 0.65,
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
        &self,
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

        let turret_drop_threat = profile.barrack_share >= 0.4
            && profile.turret_share < 0.6
            && view.visible_zones.iter().any(|&(tid, ex, ey, er, is_hive, shield_sec)| {
                if is_hive || shield_sec > 0.5 {
                    return false;
                }
                let d = (ex - view.own_zone.x).hypot(ey - view.own_zone.y);
                let close = d <= view.own_zone.radius + er + 260.0;
                close
                    && memory.get(&tid).is_some_and(|kt| {
                        kt.turret_power > view.own_turret_power * 1.25 && kt.turret_power >= 3.5
                    })
            });

        // Fast turret cruisers (>145 px/s) kite pure Titan pushes without burning EscapeTP
        let non_titan_threat_near = view.visible_enemy_units.iter().any(|eu| {
            eu.kind != 2
                && (eu.x - view.own_zone.x).hypot(eu.y - view.own_zone.y)
                    <= view.own_zone.radius + 260.0
        });
        let can_kite_titans = view.base_speed > 145.0
            && view.turrets >= 2
            && !non_titan_threat_near
            && hq_ratio > 0.68
            && !turret_drop_threat;

        let losing_local_fight = !can_kite_titans && enemy_local_power > own_def * 1.30 && enemy_local_power >= 3.0;
        let fast_outer_collapse = mission.recent_dps_pct_per_sec >= 6.0 && losing_local_fight;
        let critical = (losing_local_fight && hq_ratio < 0.65) || fast_outer_collapse || hq_ratio < 0.45 || turret_drop_threat;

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

        best.map(|(_, tx, ty)| (tx, ty))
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

    fn eval_base_focus_and_move(
        &self,
        view: &BotView,
        profile: &BotProfile,
        memory: &HashMap<PlayerId, BotKnownTarget>,
    ) -> Option<ClientMessage> {
        let ring1_r = self.config.world.ring1_radius;
        let ring2_r = self.config.world.ring2_radius;
        let min_r = self.min_radius_for_hq(view.hq_lvl, view.own_zone.radius);
        let max_r = (self.config.world.map_radius - view.own_zone.radius - 30.0).max(min_r);

        // 1. Base Essence orb pickup (Engines speed > 0): if visible orbs within 450 px sum >= 20 Essence,
        // steer base through the orb cluster (base magnet radius = zone_r + 76 px)!
        if view.engines > 0 && view.base_speed > 0.0 && !view.visible_essence.is_empty() {
            let mut sum_amt = 0.0_f32;
            let mut wx_sum = 0.0_f32;
            let mut wy_sum = 0.0_f32;
            for &(ox, oy, amt) in &view.visible_essence {
                let d = (ox - view.own_zone.x).hypot(oy - view.own_zone.y);
                let r = ox.hypot(oy);
                if d <= 450.0 && (min_r <= 0.0 || r >= min_r - 10.0) {
                    sum_amt += amt;
                    wx_sum += ox * amt;
                    wy_sum += oy * amt;
                }
            }
            if sum_amt >= 20.0 {
                let cx = wx_sum / sum_amt;
                let cy = wy_sum / sum_amt;
                let already = view.base_focus_building_id == 0
                    && view
                        .base_move_target
                        .is_some_and(|(mx, my)| (mx - cx).hypot(my - cy) <= 75.0);
                if !already && (cx - view.own_zone.x).hypot(cy - view.own_zone.y) > 45.0 {
                    return Some(ClientMessage::SetBaseMoveOrFocus {
                        target_x: cx,
                        target_y: cy,
                        focus_building_id: 0,
                    });
                }
                return None;
            }
        }

        if view.turrets < 2 {
            return None;
        }

        // 2. Kite Titans using base speed advantage
        if view.engines > 0 && view.base_speed >= 130.0 {
            let kite_r = view.own_zone.radius + 270.0;
            let kite_r2 = kite_r * kite_r;
            let mut tx_sum = 0.0_f32;
            let mut ty_sum = 0.0_f32;
            let mut titan_cnt = 0_u32;
            for eu in &view.visible_enemy_units {
                if eu.kind != 2 {
                    continue;
                }
                let dx = eu.x - view.own_zone.x;
                let dy = eu.y - view.own_zone.y;
                if dx * dx + dy * dy <= kite_r2 {
                    tx_sum += eu.x;
                    ty_sum += eu.y;
                    titan_cnt += 1;
                }
            }
            if titan_cnt > 0 {
                let tcx = tx_sum / (titan_cnt as f32);
                let tcy = ty_sum / (titan_cnt as f32);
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

        // 3. Cruise to Beacons (including 20s telegraph) & focus active Beacons with turrets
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
                    * if profile.scout_barrack_only { 1.15 } else { 0.92 };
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
            if shield_sec > 0.1 || is_hive {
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
            if d > 520.0
                && (enemy_turrets >= view.turrets
                    || enemy_tpwr >= view.own_turret_power * 0.95
                    || view.own_turret_power < enemy_def * 0.95)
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
            let score = ((view.own_turret_power / enemy_def.max(1.0)).min(2.2) * 0.45)
                / (1.0 + d / 900.0)
                * if profile.scout_barrack_only { 1.35 } else { 1.0 };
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

        let min_ratio = if profile.scout_barrack_only { 1.05 } else { 1.15 };
        let close_skip_pad = engine_approach_dist.max(if profile.scout_barrack_only {
            90.0
        } else {
            120.0
        });

        let mut best: Option<(f32, PlayerId, (f32, f32), (f32, f32))> = None;
        for &(tid, ex, ey, er, is_hive, shield_sec) in &view.visible_zones {
            // Strict shield filter: NEVER base-drop onto a shielded target!
            if shield_sec > 0.5 || is_hive {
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
            if target_turrets >= view.turrets || kt.turret_power >= view.own_turret_power * 0.95 {
                continue;
            }
            let enemy_def = kt.turret_power + kt.defending_unit_power * 0.7;
            if view.own_turret_power < enemy_def * min_ratio {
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

        // Hungry Lv1 launch threshold vs Lv2-3 wave threshold
        let cap = usize::from(view.unit_cap).max(1);
        let wave_ready_slots = if profile.scout_barrack_only {
            if view.hq_lvl <= 1 { 2 } else { 1 }
        } else if view.hq_lvl <= 1 {
            // Lv1 hungry threshold: 3-4 slots (or >= 50% cap) so bots immediately fight for 35% combat energy
            ((cap * 50) / 100).clamp(3, 4).min(cap)
        } else {
            ((cap * profile.wave_cap_pct.max(60)) / 100).max(8).min(cap)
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

        // 0. Pressure-field safety recall: pull squad out if dragged deep into a lower ring (non-BorderBully)
        let active_sq_early = view.live_squads.first().map(|&(sq, _, _, _)| sq);
        if !profile.prefer_border_camp && view.hq_lvl >= 2 {
            let border_r = if view.hq_lvl == 2 {
                self.config.world.ring1_radius
            } else {
                self.config.world.ring2_radius
            };
            if let Some(sq) = active_sq_early {
                if squad_pos.0.hypot(squad_pos.1) < border_r - 120.0 {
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
        let defend_prop = self.eval_mission_defend_home(view, mission, finishing_critical_obj);
        // 2. Essence orbs removed (instant trophy payout)
        let orb_prop: Option<MissionProposal> = None;
        // 3. Check Beacon contest
        let beacon_prop = if wave_ready {
            self.eval_mission_contest_beacon(view, profile, squad_pos)
        } else {
            None
        };
        // 4. Check SiegeBase (strictly unshielded shield_sec <= 2.0!)
        let siege_prop = if wave_ready && !profile.scout_barrack_only {
            self.eval_mission_siege_base(view, profile, memory, squad_pos, mission)
        } else {
            None
        };
        // 5. Check RaidHive (Lv1-2 with >= 2 Archers or damaged Hive)
        let hive_prop = if wave_ready {
            self.eval_mission_raid_hive(view, profile, memory, squad_pos)
        } else {
            None
        };
        // 6. Check Scout (steady 10s sector/heat/top3 patrol)
        let scout_prop = if wave_ready || (profile.scout_barrack_only && view.own_units_count >= 1) {
            self.eval_mission_scout(view, profile, mission, squad_pos, scout_ang)
        } else {
            None
        };
        // 7. Fallback Rally (gather wave at home)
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

        // Check whether the CURRENT mission is still valid (not dead, not shielded, not completed, not retreating)
        let current_valid = self.is_current_mission_valid(view, memory, mission, squad_pos, wave_ready);

        // Pick best candidate among all evaluated proposals
        let mut best = rally_prop;
        for cand in [defend_prop, orb_prop, beacon_prop, siege_prop, hive_prop, scout_prop]
            .into_iter()
            .flatten()
        {
            if cand.utility > best.utility {
                best = cand;
            }
        }

        // Hysteresis gate:
        // Allow switching mission ONLY if:
        // (1) Current mission is invalid / completed / target died or shielded, OR
        // (2) Critical interrupt: DefendHome or high-value VacuumOrbs jackpot, OR
        // (3) now >= commit_until_tick AND new utility >= 1.5x current utility (or staying in same mission type)
        let is_critical_interrupt = best.mission == SquadMission::DefendHome
            || (best.mission == SquadMission::VacuumOrbs && best.utility >= 1.25);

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

        // If switch blocked by hysteresis, keep current mission's proposal if available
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
            // Stay on current mission without churning
            match mission.mission {
                SquadMission::DefendHome => defend_prop.unwrap_or(rally_prop),
                SquadMission::VacuumOrbs => orb_prop.unwrap_or(rally_prop),
                SquadMission::ContestBeacon => beacon_prop.unwrap_or(rally_prop),
                SquadMission::SiegeBase => siege_prop.unwrap_or(rally_prop),
                SquadMission::RaidHive => hive_prop.unwrap_or(rally_prop),
                SquadMission::Scout => scout_prop.unwrap_or(rally_prop),
                SquadMission::Rally => rally_prop,
            }
        };

        // Emit Squad Movement / Focus / Recall command with strict Anti-Spam Deduplication:
        // - Never resend if focus_building_id == last_cmd_focus_id (and alive)
        // - Never resend if target_pos is within 80 px of last_cmd_target_pos and < 60 ticks (3s) elapsed
        //   (also applies when squad is on base_rally inside base vision so we never spam every cycle!)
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
        } else if chosen.mission != SquadMission::Rally {
            let (tx, ty) = chosen.target_pos;
            let fbid = chosen.focus_building_id;
            let hits_shield = chosen.mission != SquadMission::DefendHome
                && self.point_inside_shielded_zone(view, tx, ty);

            // Single-squad discipline: if an active squad exists, command THAT squad;
            // only launch from garrison (squad=0) when no combat squad is out yet.
            let cmd_squad = active_sq.unwrap_or(0);

            let same_focus = fbid != 0
                && mission.last_cmd_focus_id == Some(fbid)
                && (active_sq.is_some() || now.saturating_sub(mission.last_cmd_tick) < 60);
            let same_spot = fbid == 0
                && mission.last_cmd_focus_id == Some(0)
                && mission
                    .last_cmd_target_pos
                    .is_some_and(|(lx, ly)| (lx - tx).hypot(ly - ty) < 110.0)
                && now.saturating_sub(mission.last_cmd_tick) < 80;
            // Extra throttle for VacuumOrbs / Scout / ContestBeacon movement so moving centroids don't churn commands
            let mission_throttle = matches!(
                chosen.mission,
                SquadMission::VacuumOrbs | SquadMission::Scout | SquadMission::ContestBeacon
            ) && fbid == 0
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
        memory: &HashMap<PlayerId, BotKnownTarget>,
        mission: &SquadMissionState,
        squad_pos: (f32, f32),
        wave_ready: bool,
    ) -> bool {
        let now = view.tick;
        match mission.mission {
            SquadMission::Rally => !wave_ready,
            SquadMission::DefendHome => {
                now < mission.defend_hold_until_tick
                    || mission.recent_dps_pct_per_sec >= 3.0
                    || view.enemy_non_hive_threat_power > view.own_turret_power * 0.60
            }
            SquadMission::VacuumOrbs => {
                now < mission.orb_sweep_until_tick || !view.visible_essence.is_empty()
            }
            SquadMission::ContestBeacon => {
                view.attractors.iter().any(|a| a.id == mission.target_attractor_id)
            }
            SquadMission::SiegeBase => {
                let tid = mission.target_player_id;
                if tid == 0 || view.target_shield_sec(tid, memory) > 0.1 {
                    return false;
                }
                let Some(kt) = memory.get(&tid) else {
                    return false;
                };
                // Retreat if wave collapsed < 30% cap while target HQ still > 25% HP
                let cap = usize::from(view.unit_cap).max(1);
                let hq_ratio = (kt.hq_hp as f32) / (kt.hq_max_hp.max(1) as f32);
                if view.own_unit_slots * 100 < cap * 30 && view.own_units_count < 3 && hq_ratio > 0.25 {
                    return false;
                }
                true
            }
            SquadMission::RaidHive => {
                let tid = mission.target_player_id;
                if tid == 0 || view.hq_lvl > 2 {
                    return false;
                }
                memory.contains_key(&tid) && (view.own_archers >= 1 || view.own_unit_slots >= 4)
            }
            SquadMission::Scout => {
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
        let heavy_dmg = mission.recent_dps_pct_per_sec >= 3.0;
        let perimeter_overwhelmed = real_threat >= 2.0 && real_threat > view.own_turret_power * 0.60;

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

    fn eval_mission_vacuum_orbs(
        &self,
        view: &BotView,
        profile: &BotProfile,
        mission: &SquadMissionState,
        squad_pos: (f32, f32),
    ) -> Option<MissionProposal> {
        let min_cluster = if view.hq_lvl <= 1 { 8.0_f32 } else { 15.0_f32 };
        let ring1_r = self.config.world.ring1_radius;
        let ring2_r = self.config.world.ring2_radius;

        // Cluster nearby visible orbs within 240 px of each other and pick the highest value/distance cluster
        let mut best_cluster: Option<(f32, f32, f32, f32)> = None; // (score, sum_amt, cx, cy)
        for &(ox, oy, amt) in &view.visible_essence {
            let d_squad = (ox - squad_pos.0).hypot(oy - squad_pos.1);
            let d_base = (ox - view.own_zone.x).hypot(oy - view.own_zone.y);
            let d = d_squad.min(d_base);
            if d > 880.0 || self.point_inside_shielded_zone(view, ox, oy) {
                continue;
            }
            if self.pressure_survival(view, ox.hypot(oy), 3.0, ring1_r, ring2_r) < 0.65 {
                continue;
            }
            let mut sum_amt = 0.0_f32;
            let mut wx = 0.0_f32;
            let mut wy = 0.0_f32;
            for &(px, py, pamt) in &view.visible_essence {
                if (px - ox).hypot(py - oy) <= 240.0 {
                    sum_amt += pamt;
                    wx += px * pamt;
                    wy += py * pamt;
                }
            }
            let in_post_kill_window = view.tick < mission.orb_sweep_until_tick;
            if sum_amt < min_cluster && !in_post_kill_window && amt < 5.0 {
                continue;
            }
            let cx = wx / sum_amt.max(1.0);
            let cy = wy / sum_amt.max(1.0);
            if self.point_inside_shielded_zone(view, cx, cy) {
                continue;
            }
            let val_boost = (sum_amt / 20.0).clamp(0.65, 2.4);
            let u = (0.95 * val_boost * profile.w_orbs) / (1.0 + d / 260.0);
            if best_cluster.is_none_or(|(bs, _, _, _)| u > bs) {
                best_cluster = Some((u, sum_amt, cx, cy));
            }
        }

        if let Some((u, sum_amt, cx, cy)) = best_cluster {
            let jackpot_bonus = if sum_amt >= 25.0 || view.tick < mission.orb_sweep_until_tick {
                1.25
            } else {
                1.0
            };
            return Some(MissionProposal {
                mission: SquadMission::VacuumOrbs,
                utility: (u * jackpot_bonus).clamp(0.75, 1.55),
                target_player_id: 0,
                target_attractor_id: 0,
                target_pos: (cx, cy),
                focus_building_id: 0,
                want_reinforce: false,
                commit_ticks: 90,
                recall_home: false,
            });
        }

        // During post-kill 4.5s sweep window, hold near kill spot even while 0.4s burst delay elapses
        if view.tick < mission.orb_sweep_until_tick {
            if let Some((kx, ky)) = mission.target_pos {
                if !self.point_inside_shielded_zone(view, kx, ky) {
                    return Some(MissionProposal {
                        mission: SquadMission::VacuumOrbs,
                        utility: 1.35,
                        target_player_id: 0,
                        target_attractor_id: 0,
                        target_pos: (kx, ky),
                        focus_building_id: 0,
                        want_reinforce: false,
                        commit_ticks: 90,
                        recall_home: false,
                    });
                }
            }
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
            if !profile.prefer_border_camp && (a_ring < view.hq_lvl || surv < 0.65) {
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
            let opp_snipe = if profile.prefer_opportunist && !is_telegraph && hp_ratio < 0.30 {
                1.30
            } else {
                1.0
            };
            let u = ((0.82 * phase_mult * ring_match * surv * opp_snipe) / (1.0 + d / 2400.0))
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
            if view.target_shield_sec(tid, memory) > 0.1 {
                continue;
            }
            let tr = kt.x.hypot(kt.y);
            let surv = self.pressure_survival(view, tr, 8.0, ring1_r, ring2_r);
            if !profile.prefer_border_camp && border_r > 0.0 && (tr < border_r - 60.0 || surv < 0.60) {
                continue;
            }
            let def = kt.turret_power + kt.defending_unit_power * 1.1 + ((kt.hq_hp as f32) / 700.0).max(0.75);
            let effective_power = view.own_combat_power * surv;
            let win_ratio = effective_power / def;
            if win_ratio < profile.min_win_ratio {
                continue;
            }
            let d = (kt.x - squad_pos.0).hypot(kt.y - squad_pos.1).min((kt.x - view.own_zone.x).hypot(kt.y - view.own_zone.y));
            let hp_ratio = (kt.hq_hp as f32) / (kt.hq_max_hp.max(1) as f32);
            let finish = if hp_ratio < 0.55 { 1.45 } else { 1.0 };
            let opp_bonus = if profile.prefer_opportunist && hp_ratio < 0.75 { 1.38 } else { 1.0 };
            let naked_bonus = if kt.turret_power < 0.5 || kt.defending_unit_power < 0.5 { 1.35 } else { 1.0 };

            let u = ((0.68 * finish * opp_bonus * naked_bonus * win_ratio.min(2.0) * 0.52)
                / (1.0 + d / 1500.0))
                * profile.w_attack;

            // Keep existing focused module if still alive on this target; else pick one on chew-in ray
            let keep_focus = mission
                .last_cmd_focus_id
                .filter(|&fid| fid != 0)
                .and_then(|fid| {
                    view.visible_enemy_buildings
                        .iter()
                        .find(|b| b.0 == fid && b.1 == tid)
                        .copied()
                });
            let chosen_b = keep_focus.or_else(|| {
                view.visible_enemy_buildings
                    .iter()
                    .filter(|b| b.1 == tid)
                    .min_by_key(|b| {
                        let prio = if profile.prefer_node_snipe {
                            // NodeSniper: surgical focus on Generators, Nodes, Factories, Engines
                            match b.2 {
                                1 => 0_u8,
                                5 => 1,
                                3 => 2,
                                6 => 3,
                                0 => 4,
                                _ => 5,
                            }
                        } else {
                            // Assault profiles: Factories -> Engines -> Turrets -> Nodes -> HQ
                            match b.2 {
                                3 => 0_u8,
                                6 => 1,
                                2 => 2,
                                5 => 3,
                                0 => 4,
                                _ => 5,
                            }
                        };
                        let dist_i = ((b.3 - squad_pos.0).hypot(b.4 - squad_pos.1) as u32) / 40;
                        (prio, dist_i)
                    })
                    .copied()
            });
            let (fx, fy, fbid) = chosen_b
                .map(|(bid, _, _, bx, by, _)| (bx, by, bid))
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
        // Only raid Hives on Lv1-2 with >= 2 Archers (265 px outranges Hive Lv2 turret 255 px)
        // OR if a Hive is already damaged / contested in red fog.
        if view.hq_lvl > 2 || profile.w_hive <= 0.1 {
            return None;
        }
        let mut mem_ids: Vec<PlayerId> = memory.keys().copied().collect();
        mem_ids.sort_unstable();

        let mut best: Option<MissionProposal> = None;
        for tid in mem_ids {
            let Some(kt) = memory.get(&tid) else {
                continue;
            };
            if !kt.is_hive {
                continue;
            }
            let hp_ratio = (kt.hq_hp as f32) / (kt.hq_max_hp.max(1) as f32);
            let contested = view
                .red_fog
                .iter()
                .any(|&(hx, hy, _)| (hx - kt.x).hypot(hy - kt.y) <= 400.0);
            let can_outrange = view.own_archers >= 2;
            if !can_outrange && hp_ratio > 0.65 && !contested {
                continue; // Never suicide pure Lv1 Raiders into healthy Lv2 Hive turrets
            }
            let d = (kt.x - squad_pos.0).hypot(kt.y - squad_pos.1).min((kt.x - view.own_zone.x).hypot(kt.y - view.own_zone.y));
            if d > 1600.0 {
                continue;
            }
            // Focus nearest Hive Turret first (Archers outrange 265 vs 255), then Hive HQ!
            let focus_b = view
                .visible_enemy_buildings
                .iter()
                .filter(|b| b.1 == tid)
                .min_by_key(|b| {
                    let prio = match b.2 {
                        2 => 0_u8,
                        0 => 1,
                        3 => 2,
                        _ => 3,
                    };
                    let dist_i = ((b.3 - squad_pos.0).hypot(b.4 - squad_pos.1) as u32) / 30;
                    (prio, dist_i)
                })
                .copied();
            let (fx, fy, fbid) = focus_b
                .map(|(bid, _, _, bx, by, _)| (bx, by, bid))
                .unwrap_or((kt.x, kt.y, 0));

            let dmg_bonus = if hp_ratio < 0.65 { 1.35 } else { 1.0 };
            let u = ((0.76 * dmg_bonus) / (1.0 + d / 1400.0)) * profile.w_hive;
            let prop = MissionProposal {
                mission: SquadMission::RaidHive,
                utility: u.clamp(0.2, 1.25),
                target_player_id: tid,
                target_attractor_id: 0,
                target_pos: (fx, fy),
                focus_building_id: fbid,
                want_reinforce: profile.uses_reinforce && view.hq_lvl == 1,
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

        let in_own_ring = |x: f32, y: f32| {
            let r = x.hypot(y);
            r >= min_scout_r
                && r <= max_scout_r + 300.0
                && (profile.prefer_border_camp
                    || self.pressure_survival(view, r, 4.0, ring1_r, ring2_r) >= 0.70)
        };

        // Priority: fresh Combat Heat -> Top-3 in own ring -> next unvisited sector in own ring
        let target = if let Some(&(hx, hy, _)) = view
            .red_fog
            .iter()
            .find(|&&(x, y, _)| in_own_ring(x, y) && !self.point_inside_shielded_zone(view, x, y))
        {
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

        Some(MissionProposal {
            mission: SquadMission::Scout,
            utility: (0.46 * profile.w_scout).clamp(0.30, 0.65),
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
            if is_hive || shield_sec <= 0.1 {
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
