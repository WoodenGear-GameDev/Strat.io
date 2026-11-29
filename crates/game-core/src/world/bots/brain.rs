use std::collections::HashMap;
use std::f32::consts::TAU;

use crate::metrics::BotProfileId;
use crate::protocol::ClientMessage;
use crate::types::{BotKnownTarget, PlayerId};

use super::super::World;
use super::budget::EnergyBudget;
use super::memory::BotView;
use super::profiles::BotProfile;

enum UtilityAction {
    Cmd(ClientMessage),
    OffensiveTp(f32, f32),
    EscapeTp(f32, f32),
}

impl World {
    /// Evaluates candidate actions (`0.0..1.0` * `BotProfile` weights) and executes at most 2 commands
    /// per decision cycle (human APM cap: 1-2 commands every 5-10 ticks).
    pub(super) fn bot_run_utility_brain(
        &mut self,
        pid: PlayerId,
        profile: &BotProfile,
        view: &BotView,
        memory: &HashMap<PlayerId, BotKnownTarget>,
        scout_ang: &mut f32,
    ) {
        let budget = EnergyBudget::compute(view, profile, &self.config.world);
        let mut cmds_left: u8 = 2;

        // 0. Energy-protection barrack pause/unpause (1 command if needed)
        if let Some(pause_cmd) = budget.pick_barrack_pause_cmd(view, profile) {
            let _ = self.apply_command(pid, pause_cmd);
            cmds_left -= 1;
        } else if let Some(cfg_cmd) = Self::pick_barrack_unit_config_cmd(view, profile) {
            let _ = self.apply_command(pid, cfg_cmd);
            cmds_left -= 1;
        }
        if cmds_left == 0 {
            return;
        }

        // Collect scored candidates (utility, action)
        let mut candidates: Vec<(f32, UtilityAction)> = Vec::with_capacity(8);

        // 1. PointRepair (HQ / Node / front Turret under focus when budget allows)
        if let Some((u, cmd)) = self.eval_point_repair(view, profile, &budget) {
            candidates.push((u * profile.w_repair, UtilityAction::Cmd(cmd)));
        }

        // 2. DefensiveEscapeTP (critical HQ HP, losing local DPS, or hostile turret base-drop)
        if !view.pending_teleport {
            if let Some((u, tx, ty)) = self.eval_escape_tp(pid, view, profile, &budget, memory) {
                candidates.push((u * profile.w_escape_tp, UtilityAction::EscapeTp(tx, ty)));
            }
        }

        // 3. RecallHome (when base is under threat and undefended)
        if let Some((u, cmd)) = self.eval_recall_home(view, profile) {
            candidates.push((u * profile.w_recall, UtilityAction::Cmd(cmd)));
        }

        // 4. Build / Upgrade (HQ -> Generators / Turrets / Barracks / Nodes using HexLayoutSolver)
        if let Some((u, cmd)) = self.eval_eco_build_or_upgrade(pid, view, profile, &budget) {
            candidates.push((u * profile.w_eco, UtilityAction::Cmd(cmd)));
        }

        // 5a. BaseFocus & Engine pursuit (turret bases focus fire and fly in on Engines)
        if let Some((u, cmd)) = self.eval_base_focus_and_move(view, profile, memory) {
            candidates.push((u, UtilityAction::Cmd(cmd)));
        }

        // 5b. OffensiveBaseDrop (TurretDropper / BorderBully / Hybrid jump to clearance)
        if !view.pending_teleport && profile.w_base_drop > 0.05 {
            if let Some((u, tx, ty)) = self.eval_offensive_base_drop(pid, view, profile, memory) {
                candidates.push((u * profile.w_base_drop, UtilityAction::OffensiveTp(tx, ty)));
            }
        }

        // 6. Attack / Raid / ContestBeacon / KillHive
        if let Some((u, cmd, reinforce_cmd)) = self.eval_army_attack(view, profile, memory) {
            candidates.push((u, UtilityAction::Cmd(cmd)));
            if let Some(rc) = reinforce_cmd {
                candidates.push((u * 0.72, UtilityAction::Cmd(rc)));
            }
        }

        // 7. Scout (Beacons -> Red Fog -> Top-3 -> Ring sector patrol)
        if profile.w_scout > 0.05 {
            if let Some((u, cmd)) = self.eval_scout(view, profile, scout_ang) {
                candidates.push((u * profile.w_scout, UtilityAction::Cmd(cmd)));
            }
        }

        // Sort deterministically by descending utility
        candidates.sort_by(|a, b| b.0.total_cmp(&a.0));

        for (_, action) in candidates {
            if cmds_left == 0 {
                break;
            }
            let ok = match action {
                UtilityAction::Cmd(msg) => self.apply_command(pid, msg).is_none(),
                UtilityAction::OffensiveTp(tx, ty) => {
                    let res = self
                        .apply_command(
                            pid,
                            ClientMessage::TeleportZone {
                                target_x: tx,
                                target_y: ty,
                            },
                        )
                        .is_none();
                    if res && self.metrics_enabled {
                        self.metrics.tp_attack_count += 1;
                    }
                    res
                }
                UtilityAction::EscapeTp(tx, ty) => {
                    let res = self
                        .apply_command(
                            pid,
                            ClientMessage::TeleportZone {
                                target_x: tx,
                                target_y: ty,
                            },
                        )
                        .is_none();
                    if res {
                        if self.metrics_enabled {
                            self.metrics.tp_escape_count += 1;
                            if view.hq_lvl >= 3 {
                                self.metrics.tp_escape_lv3_attempts += 1;
                            }
                        }
                        if let Some(p) = self.players.get_mut(&pid) {
                            p.escape_tp_deadline = p.survival_sec + 10.0;
                            p.escape_tp_was_lv3 = view.hq_lvl >= 3;
                        }
                    }
                    res
                }
            };
            if ok {
                cmds_left -= 1;
            }
        }
    }

    fn eval_point_repair(
        &self,
        view: &BotView,
        profile: &BotProfile,
        budget: &EnergyBudget,
    ) -> Option<(f32, ClientMessage)> {
        if profile.w_repair <= 0.05 {
            return None;
        }
        let per_hp = self.config.world.repair_energy_per_hp.max(0.01);
        let in_fight = view.in_combat || view.enemy_threat_power > 0.5;
        // Only spend energy strictly above reserve
        if budget.spendable < per_hp * 50.0 {
            return None;
        }

        let mut best: Option<(f32, u32)> = None;
        for b in &view.own_buildings {
            if b.hp >= b.max_hp || b.repairing {
                continue;
            }
            // Under focus: never repair normal modules (Generators/Barracks/Turrets), only HQ or critical Node
            if in_fight && b.kind != 0 && b.kind != 5 {
                continue;
            }
            let ratio = (b.hp as f32) / (b.max_hp.max(1) as f32);
            let thr = if in_fight { 0.65 } else { 0.72 };
            if ratio > thr {
                continue;
            }
            let prio = match b.kind {
                0 => (1.0 - ratio) * 1.15,
                5 => (1.0 - ratio) * 0.95,
                2 => (1.0 - ratio) * 0.55,
                _ => (1.0 - ratio) * 0.35,
            };
            if best.is_none_or(|(bp, _)| prio > bp) {
                best = Some((prio, b.id));
            }
        }
        best.map(|(u, bid)| (u.clamp(0.1, 1.0), ClientMessage::RepairBuilding { building_id: bid }))
    }

    fn eval_escape_tp(
        &self,
        pid: PlayerId,
        view: &BotView,
        profile: &BotProfile,
        budget: &EnergyBudget,
        memory: &HashMap<PlayerId, BotKnownTarget>,
    ) -> Option<(f32, f32, f32)> {
        let hq_ratio = (view.hq_hp as f32) / (view.hq_max_hp.max(1) as f32);
        let own_def = (view.own_turret_power + view.defending_unit_power).max(1.5);
        // TempoHybrid / hybrid reaction to hostile TurretDropper base-drop: kite away instead of trading turrets
        let turret_drop_threat = profile.barrack_share >= 0.4
            && profile.turret_share < 0.6
            && view.visible_zones.iter().any(|&(tid, ex, ey, er, is_hive, is_prot)| {
                if is_hive || is_prot {
                    return false;
                }
                let d = (ex - view.own_zone.x).hypot(ey - view.own_zone.y);
                let close = d <= view.own_zone.radius + er + 260.0;
                close
                    && memory
                        .get(&tid)
                        .is_some_and(|kt| kt.turret_power > view.own_turret_power * 1.15 && kt.turret_power >= 3.0)
            });
        // Fast turret cruisers (>150 px/s) can outrun and kite pure Titan pushes without burning EscapeTP
        let non_titan_threat_near = view.visible_enemy_units.iter().any(|eu| {
            eu.kind != 2
                && (eu.x - view.own_zone.x).hypot(eu.y - view.own_zone.y)
                    <= view.own_zone.radius + 260.0
        });
        let can_kite_titans = view.base_speed > 150.0
            && view.turrets >= 2
            && !non_titan_threat_near
            && hq_ratio > 0.72
            && !turret_drop_threat;
        let outnumbered = !can_kite_titans
            && view.enemy_threat_power >= own_def * 1.5
            && view.enemy_threat_power >= 3.0;
        let critical = hq_ratio <= 0.70 || outnumbered || turret_drop_threat;
        if !critical || view.energy < budget.escape_tp_cost_est * 0.85 {
            return None;
        }
        let min_r = self.min_radius_for_hq(view.hq_lvl, view.own_zone.radius);
        let max_r = (self.config.world.map_radius - view.own_zone.radius - 40.0).max(min_r);
        let cur_ang = view.own_zone.y.atan2(view.own_zone.x);
        let target_r = self.equilibrium_radius(pid).clamp(min_r, max_r);
        let r_eq = self.equilibrium_radius(pid);
        let wcfg = &self.config.world;

        // Gather candidate visible points in own ring at 400..900 px and pick the safest one
        let mut candidates: Vec<(f32, f32)> = Vec::with_capacity(16);
        for &(dx, dy) in view.squad_unit_positions.iter().step_by(2) {
            let r = dx.hypot(dy);
            let d = (dx - view.own_zone.x).hypot(dy - view.own_zone.y);
            if r >= min_r && r <= max_r && (400.0..=900.0).contains(&d) {
                candidates.push((dx, dy));
            }
        }
        // Also sample own base vision perimeter (8 directions) in case no scouts are nearby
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
            // Safety score: distance to nearest visible enemy unit/zone; avoid fleeing into higher rings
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

        best.map(|(_, tx, ty)| {
            let urgency = if turret_drop_threat {
                0.97
            } else if outnumbered {
                0.96
            } else {
                (1.15 - hq_ratio).clamp(0.55, 1.0)
            };
            (urgency * if profile.w_escape_tp >= 1.0 { 1.0 } else { 0.85 }, tx, ty)
        })
    }

    fn eval_recall_home(&self, view: &BotView, profile: &BotProfile) -> Option<(f32, ClientMessage)> {
        if view.live_squads.is_empty() {
            return None;
        }
        // 1. Recall squad dragged >150 px deep into a lower-ring pressure field (non-BorderBully)
        if !profile.prefer_border_camp && view.hq_lvl >= 2 {
            let border_r = if view.hq_lvl == 2 {
                self.config.world.ring1_radius
            } else {
                self.config.world.ring2_radius
            };
            for &(sq, _, cx, cy) in &view.live_squads {
                if cx.hypot(cy) < border_r - 150.0 {
                    return Some((
                        0.86,
                        ClientMessage::ArmyCommand {
                            squad: sq,
                            mode: 0,
                            target_x: 0.0,
                            target_y: 0.0,
                        },
                    ));
                }
            }
        }
        if view.enemy_threat_power < 2.0 {
            return None;
        }
        let under_defended = view.defending_unit_power + view.own_turret_power * 0.8
            < view.enemy_threat_power * 1.05;
        if !under_defended {
            return None;
        }
        // 2. Recall closest active squad back to home garrison (⌂ Домой: mode 0)
        let mut best_sq: Option<(u8, f32)> = None;
        for &(sq, _, cx, cy) in &view.live_squads {
            let d2 = (cx - view.own_zone.x).powi(2) + (cy - view.own_zone.y).powi(2);
            if best_sq.is_none_or(|(_, bd2)| d2 < bd2) {
                best_sq = Some((sq, d2));
            }
        }
        best_sq.map(|(sq, _)| {
            (
                0.92,
                ClientMessage::ArmyCommand {
                    squad: sq,
                    mode: 0,
                    target_x: 0.0,
                    target_y: 0.0,
                },
            )
        })
    }

    fn eval_eco_build_or_upgrade(
        &mut self,
        pid: PlayerId,
        view: &BotView,
        profile: &BotProfile,
        budget: &EnergyBudget,
    ) -> Option<(f32, ClientMessage)> {
        // 1. Always upgrade HQ when trophies & energy allow
        if view.hq_id != 0 && view.hq_lvl < 3 && view.own_buildings.len() >= 2 {
            if let Some((e_cost, t_cost)) = self.building_upgrade_cost(0, view.hq_lvl) {
                if view.energy >= e_cost && view.trophies >= t_cost {
                    return Some((
                        0.98,
                        ClientMessage::UpgradeBuilding {
                            building_id: view.hq_id,
                        },
                    ));
                }
            }
        }

        let _ = self.ensure_base_grid(pid);
        let (free_hexes, free_rhombuses) = self
            .base_grid_cache
            .get(&pid)
            .map(|c| (c.free_hexes.len(), c.free_rhombuses.len()))
            .unwrap_or((0, 0));

        // Spendable budget (allow full energy during early opener when no turrets are fighting)
        let avail_e = if view.own_buildings.len() < 7 && !view.in_combat {
            view.energy
        } else {
            budget.spendable
        };

        // Determine desired building kind based on BotProfile turret_share / barrack_share
        let target_gens = usize::from(view.hq_lvl) * profile.target_gens_per_hq;
        let combat_total = view.turrets + view.barracks;
        let want_turret = profile.turret_share > 0.0
            && (profile.barrack_share <= 0.0
                || (combat_total == 0 && profile.turret_share >= 0.5)
                || (view.turrets as f32) < (combat_total as f32 + 1.0) * profile.turret_share);
        let want_barrack = profile.barrack_share > 0.0 && !want_turret;

        let target_engines = match profile.id {
            BotProfileId::TurretDropper => match view.hq_lvl {
                0 | 1 | 2 => 1,
                _ => 2,
            },
            BotProfileId::TempoHybrid => match view.hq_lvl {
                0 | 1 => 0,
                2 => 1,
                _ => {
                    if view.nodes >= 1 {
                        2
                    } else {
                        1
                    }
                }
            },
            _ => {
                if view.hq_lvl >= 3 {
                    profile.target_engines_lv3
                } else {
                    profile.target_engines_lv12
                }
            }
        };
        let next_hq_t_cost = if view.hq_lvl < 3 {
            self.building_upgrade_cost(0, view.hq_lvl)
                .map(|(_, t)| t)
                .unwrap_or(0.0)
        } else {
            0.0
        };
        // Respect new Engine Essence prices (35/65/120): don't burn Essence on Engines when close to HQ tier upgrade
        let engine_build_allowed = next_hq_t_cost <= 0.0
            || (view.engines == 0 && view.trophies < next_hq_t_cost * 0.60)
            || (view.engines > 0 && view.trophies < next_hq_t_cost * 0.45);
        let engine_t_cost = self
            .config
            .building_by_kind(6)
            .and_then(|c| c.levels.first())
            .map(|l| l.trophy_cost)
            .unwrap_or(35.0);
        let node_t_cost = self.node_trophy_cost(view.nodes as i32);
        let hybrid_ring3_nodes =
            profile.id == BotProfileId::TempoHybrid && view.nodes < profile.desired_nodes;
        let dropper_needs_engines = profile.id == BotProfileId::TurretDropper
            && view.hq_lvl >= 3
            && (view.engines < target_engines
                || view
                    .own_buildings
                    .iter()
                    .any(|b| b.kind == 6 && b.level < 3));
        // Keep 1 free hex slot at HQ Lv2-Lv3 for TurretDropper's 2nd Engine (since Lv2 & Lv3 share core_hex_radius=2)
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
        let build_kind_cand: Option<(u8, f32)> = if view.gens < 4 && free_rhombuses > 0 {
            Some((1, 0.88))
        } else if profile.scout_barrack_only && view.barracks == 0 && free_hexes > 0 {
            Some((3, 0.87))
        } else if combat_total == 0 && free_hexes > 0 {
            Some((if profile.turret_share >= 0.5 { 2 } else { 3 }, 0.86))
        } else if view.engines < target_engines
            && engine_build_allowed
            && free_hexes > 0
            && (combat_total >= 2 || (profile.scout_barrack_only && combat_total >= 1))
            && view.trophies >= engine_t_cost
            && (profile.scout_barrack_only || view.hq_lvl >= 2)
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
            // Keep the last open hex available for a Node or TurretDropper's Lv3 Engine
            None
        } else if view.engines < target_engines
            && engine_build_allowed
            && free_hexes > 0
            && combat_total >= 2
            && view.trophies >= engine_t_cost
        {
            Some((6, 0.80))
        } else if view.gens < target_gens && free_rhombuses > 0 && (free_hexes >= 2 || combat_total >= 2) {
            Some((1, 0.74))
        } else if free_hexes > 0 {
            if want_turret {
                Some((2, 0.78))
            } else if want_barrack {
                Some((3, 0.78))
            } else {
                None
            }
        } else if free_rhombuses > 0 {
            Some((1, 0.60))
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
            if profile.scout_barrack_only && b.kind == 3 {
                continue;
            }
            let Some((e_cost, t_cost)) = self.building_upgrade_cost(b.kind, b.level) else {
                continue;
            };
            if avail_e < e_cost || view.trophies < t_cost {
                continue;
            }
            if b.kind == 6 && next_hq_t_cost > 0.0 {
                // Save Essence for HQ upgrade; only allow Engine Lv1->Lv2 at HQ Lv2 when far from HQ Lv3
                if b.level >= 2 || view.hq_lvl < 2 || view.trophies >= next_hq_t_cost * 0.45 {
                    continue;
                }
            }
            let score = match b.kind {
                2 => if view.in_combat { 0.84 } else { 0.76 },
                3 => if b.level == 1 { 0.82 } else { 0.75 },
                6 => if profile.scout_barrack_only {
                    0.90
                } else if profile.id == BotProfileId::TempoHybrid {
                    0.78
                } else {
                    0.71
                },
                1 => if !view.in_combat { 0.73 } else { 0.55 },
                5 => if b.level == 1 { 0.72 } else { 0.64 },
                _ => 0.4,
            };
            if best_upg.is_none_or(|(bs, _)| score > bs) {
                best_upg = Some((score, b.id));
            }
        }

        match (best_upg, best_build) {
            (Some((us, bid)), Some((bs, _))) if us >= bs => {
                Some((us, ClientMessage::UpgradeBuilding { building_id: bid }))
            }
            (_, Some((bs, bk))) => self
                .solve_hex_slot(pid, bk, view, profile)
                .map(|(rx, ry)| {
                    (
                        bs,
                        ClientMessage::Build {
                            building_kind: bk,
                            rel_x: rx,
                            rel_y: ry,
                        },
                    )
                }),
            (Some((us, bid)), None) => {
                Some((us, ClientMessage::UpgradeBuilding { building_id: bid }))
            }
            (None, None) => None,
        }
    }

    fn eval_base_focus_and_move(
        &self,
        view: &BotView,
        profile: &BotProfile,
        memory: &HashMap<PlayerId, BotKnownTarget>,
    ) -> Option<(f32, ClientMessage)> {
        if view.turrets < 2 {
            return None;
        }
        let ring1_r = self.config.world.ring1_radius;
        let ring2_r = self.config.world.ring2_radius;
        let min_r = self.min_radius_for_hq(view.hq_lvl, view.own_zone.radius);
        let max_r = (self.config.world.map_radius - view.own_zone.radius - 30.0).max(min_r);

        // 1. Kite Titans using base speed advantage (up to 155 px/s > Titan 150 px/s)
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
                        return Some((
                            0.95,
                            ClientMessage::SetBaseMoveOrFocus {
                                target_x: kx,
                                target_y: ky,
                                focus_building_id: 0,
                            },
                        ));
                    }
                    return None;
                }
            }
        }

        // 2. Cruise to Beacons (already during 20s telegraph!) & focus active Beacons with turrets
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
                // Don't park on a Beacon if a superior enemy turret base is already camping right on it
                let blocked_by_stronger_turrets = view.visible_zones.iter().any(|&(tid, ex, ey, _, is_hive, is_prot)| {
                    if is_hive || is_prot || (ex - a.x).hypot(ey - a.y) > 440.0 {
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

        // 3. Focus & pursue visible enemy player bases (matching 6.0s Engine approach window with no dead zone)
        let max_engage_d = if view.engines > 0 {
            (view.base_speed * 6.5 + 380.0).max(1150.0)
        } else {
            520.0
        };
        let mut best_enemy: Option<(f32, u32, f32, f32)> = None;
        for &(tid, ex, ey, _er, is_hive, is_prot) in &view.visible_zones {
            if is_prot || is_hive {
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
            // Pick highest-priority visible building of this enemy (HQ -> Factory -> Turret -> Node -> any)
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

        let (score, bid, bx, by) = chosen;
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
        Some((
            score.clamp(0.55, 0.94),
            ClientMessage::SetBaseMoveOrFocus {
                target_x: bx,
                target_y: by,
                focus_building_id: bid,
            },
        ))
    }

    fn eval_offensive_base_drop(
        &self,
        pid: PlayerId,
        view: &BotView,
        profile: &BotProfile,
        memory: &HashMap<PlayerId, BotKnownTarget>,
    ) -> Option<(f32, f32, f32)> {
        if view.turrets < 2 {
            return None;
        }
        let min_r = self.min_radius_for_hq(view.hq_lvl, view.own_zone.radius);
        let max_r = (self.config.world.map_radius - view.own_zone.radius - 20.0).max(min_r);
        let r_eq = self.equilibrium_radius(pid);
        let wcfg = &self.config.world;

        // BorderBully: jump to inner ring edge if far from it
        if profile.prefer_border_camp && view.hq_lvl >= 2 {
            let own_r = view.own_zone.x.hypot(view.own_zone.y);
            if own_r > min_r + 320.0 {
                let ang = view.own_zone.y.atan2(view.own_zone.x);
                let tx = ang.cos() * (min_r + 15.0);
                let ty = ang.sin() * (min_r + 15.0);
                let dist = (tx - view.own_zone.x).hypot(ty - view.own_zone.y);
                let cost = (wcfg.teleport_base_cost
                    + (view.combat_level_sum as f32) * wcfg.teleport_module_cost
                    + dist * wcfg.teleport_dist_factor
                    + (min_r - r_eq).abs() * wcfg.teleport_ring_penalty)
                    .round();
                if view.has_vision(tx, ty)
                    && view.energy >= cost + view.turret_dps_drain * 5.0
                    && self.bot_tp_point_clear(view, tx, ty)
                {
                    return Some((0.72, tx, ty));
                }
            }
        }

        let min_ratio = if profile.scout_barrack_only { 1.05 } else { 1.15 };
        let drain_buf_sec = if profile.scout_barrack_only { 3.0 } else { 5.0 };
        // Dynamic Engine-vs-Teleport approach threshold: fly in on Engines if dist / speed <= 6.0s (~930 px at 155 px/s)
        let engine_approach_dist = if view.base_speed > 1.0 {
            view.base_speed * 6.0
        } else {
            0.0
        };
        let close_skip_pad = engine_approach_dist.max(if profile.scout_barrack_only {
            90.0
        } else {
            120.0
        });

        // Look for a visible enemy base we out-DPS with our turrets (never drop into target_turrets >= my_turrets)
        let mut best: Option<(f32, f32, f32)> = None;
        for &(tid, ex, ey, er, is_hive, is_prot) in &view.visible_zones {
            if is_prot || is_hive {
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
            let ideal_d = view.own_zone.radius + er + wcfg.teleport_zone_clearance + 14.0;
            if cur_d <= ideal_d + close_skip_pad {
                continue; // Already in turret siege range
            }
            let ang = (view.own_zone.y - ey).atan2(view.own_zone.x - ex);
            let tx = ex + ang.cos() * ideal_d;
            let ty = ey + ang.sin() * ideal_d;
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
            if view.energy < cost + view.turret_dps_drain * drain_buf_sec {
                continue;
            }
            let ratio = (view.own_turret_power / enemy_def.max(1.0)).min(2.5) / 2.5;
            if best.is_none_or(|(bu, _, _)| ratio > bu) {
                best = Some((ratio.clamp(0.45, 0.95), tx, ty));
            }
        }
        best
    }

    fn eval_army_attack(
        &self,
        view: &BotView,
        profile: &BotProfile,
        memory: &HashMap<PlayerId, BotKnownTarget>,
    ) -> Option<(f32, ClientMessage, Option<ClientMessage>)> {
        if view.own_units_count == 0 {
            return None;
        }
        let wave_thr = ((usize::from(view.unit_cap) * profile.wave_cap_pct) / 100)
            .max(profile.wave_min)
            .min(usize::from(view.unit_cap).max(1));
        let ring1_r = self.config.world.ring1_radius;
        let ring2_r = self.config.world.ring2_radius;
        let has_own_ring_beacon = !profile.scout_barrack_only
            && view.attractors.iter().any(|a| {
                Self::ring_for_radius_with(a.x.hypot(a.y), ring1_r, ring2_r) == view.hq_lvl
            });
        let has_nearby_essence = view.visible_essence.iter().any(|&(ox, oy, amt)| {
            amt >= 8.0 && (ox - view.own_zone.x).hypot(oy - view.own_zone.y) <= 680.0
        });
        let garrison_ready = view.garrison_count >= wave_thr
            || (has_own_ring_beacon && view.garrison_count >= 3)
            || (has_nearby_essence && view.garrison_count >= 1);
        if !garrison_ready && view.live_squads.is_empty() {
            return None;
        }

        let border_r = match view.hq_lvl {
            0 | 1 => 0.0,
            2 => ring1_r,
            _ => ring2_r,
        };
        let pressure_survival = |tr: f32, combat_sec: f32| -> f32 {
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
        };

        let mut best_target: Option<(f32, f32, f32, u32)> = None; // (utility, tx, ty, focus_bid)

        // 0. Scoop up visible dropped Essence orbs (especially Beacon / HQ / Hive loot piles!)
        if !view.visible_essence.is_empty() {
            for &(ox, oy, amt) in &view.visible_essence {
                let mut dist_from_force = (ox - view.own_zone.x).hypot(oy - view.own_zone.y);
                for &(_, _, sx, sy) in &view.live_squads {
                    let sd = (ox - sx).hypot(oy - sy);
                    if sd < dist_from_force {
                        dist_from_force = sd;
                    }
                }
                if dist_from_force > 750.0 {
                    continue;
                }
                let surv = pressure_survival(ox.hypot(oy), 3.0);
                if surv < 0.35 {
                    continue;
                }
                // High priority for close/rich Essence orbs so squads vacuum loot right after kills
                let val_boost = (amt / 25.0).clamp(0.45, 2.2);
                let u = (1.15 * val_boost * surv) / (1.0 + dist_from_force / 220.0);
                if best_target.is_none_or(|(bu, _, _, _)| u > bu) {
                    best_target = Some((u, ox, oy, 0));
                }
            }
        }

        // 1. Evaluate global Beacons (active + 20s telegraph) with honest Essence & pressure-field accounting
        if !profile.scout_barrack_only && view.own_combat_power >= 2.5 && profile.w_beacon > 0.1 {
            for a in &view.attractors {
                let a_r = a.x.hypot(a.y);
                let a_ring = Self::ring_for_radius_with(a_r, ring1_r, ring2_r);
                if a_ring > view.hq_lvl + 1 {
                    continue;
                }
                let surv = pressure_survival(a_r, 9.0);
                if !profile.prefer_border_camp && surv < 0.40 {
                    continue;
                }
                let d = (a.x - view.own_zone.x).hypot(a.y - view.own_zone.y);
                let is_telegraph = a.telegraph_left_sec > 0.0;
                let hp_ratio = if is_telegraph {
                    1.0
                } else {
                    (a.hp as f32) / (a.max_hp.max(1) as f32)
                };
                let phase_mult = if is_telegraph {
                    1.18
                } else if hp_ratio < 0.50 {
                    1.45
                } else {
                    1.10
                };
                let ring_match = if a_ring == view.hq_lvl {
                    1.20
                } else if a_ring > view.hq_lvl {
                    0.75
                } else {
                    0.95
                };
                let u = ((0.95 * phase_mult * ring_match * surv) / (1.0 + d / 2400.0))
                    * profile.w_beacon;
                let focus_bid = if !is_telegraph && hp_ratio < 0.35 {
                    a.id
                } else {
                    0
                };
                if best_target.is_none_or(|(bu, _, _, _)| u > bu) {
                    best_target = Some((u, a.x, a.y, focus_bid));
                }
            }
        }

        // 2. Evaluate memorized bases & hives (sorted for determinism)
        let mut mem_ids: Vec<PlayerId> = memory.keys().copied().collect();
        mem_ids.sort_unstable();
        for tid in mem_ids {
            let Some(kt) = memory.get(&tid) else {
                continue;
            };
            // Skip currently visible protected bases
            if view
                .visible_zones
                .iter()
                .any(|&(vzid, _, _, _, _, prot)| vzid == tid && prot)
            {
                continue;
            }
            let tr = kt.x.hypot(kt.y);
            let surv = pressure_survival(tr, 8.0);
            if !profile.prefer_border_camp && border_r > 0.0 && tr < border_r - 150.0 && surv < 0.35
            {
                continue;
            }
            let def = kt.turret_power + kt.defending_unit_power * 1.1 + ((kt.hq_hp as f32) / 700.0).max(0.75);
            let effective_power = view.own_combat_power * surv;
            let win_ratio = effective_power / def;
            if win_ratio < profile.min_win_ratio {
                continue;
            }
            let d = (kt.x - view.own_zone.x).hypot(kt.y - view.own_zone.y);
            let hp_ratio = (kt.hq_hp as f32) / (kt.hq_max_hp.max(1) as f32);
            let finish = if hp_ratio < 0.6 { 1.45 } else { 1.0 };
            let opp_bonus = if profile.prefer_opportunist && hp_ratio < 0.75 {
                1.4
            } else {
                1.0
            };
            // Honest bonus against undefended / turretless bases observed in BotView/SpatialMemory
            let naked_bonus = if !kt.is_hive && (kt.turret_power < 0.5 || kt.defending_unit_power < 0.5) {
                1.35
            } else {
                1.0
            };
            let w = if kt.is_hive { profile.w_hive } else { profile.w_attack };
            let u = ((0.65 * finish * opp_bonus * naked_bonus * win_ratio.min(2.0) * 0.5)
                / (1.0 + d / 1500.0))
                * w;
            // Pick a visible enemy building to focus-chew (Factories -> Engines -> Nodes -> HQ)
            let focus_b = view
                .visible_enemy_buildings
                .iter()
                .filter(|b| b.1 == tid)
                .min_by_key(|b| {
                    let prio = match b.2 {
                        3 => 0_u8,
                        6 => 1,
                        5 => 2,
                        0 => 3,
                        _ => 4,
                    };
                    (prio, b.5)
                });
            let (fx, fy, fbid) = focus_b
                .map(|&(bid, _, _, bx, by, _)| (bx, by, bid))
                .unwrap_or((kt.x, kt.y, 0));
            if best_target.is_none_or(|(bu, _, _, _)| u > bu) {
                best_target = Some((u, fx, fy, fbid));
            }
        }

        let (best_u, tx, ty, focus_bid) = best_target?;

        let make_cmd = |sq: u8| -> ClientMessage {
            if focus_bid != 0 {
                ClientMessage::SetSquadTarget {
                    squad: sq,
                    target_x: tx,
                    target_y: ty,
                    focus_building_id: focus_bid,
                }
            } else {
                ClientMessage::ArmyCommand {
                    squad: sq,
                    mode: 1,
                    target_x: tx,
                    target_y: ty,
                }
            }
        };

        // Pick squad to send (existing squad or garrison)
        let cmd = if let Some(&(sq, _, _, _)) = view.live_squads.first() {
            let already = view.squad_orders.get(&sq).is_some_and(|o| {
                o.focus_building_id == focus_bid
                    && (o.target_x - tx).powi(2) + (o.target_y - ty).powi(2) <= 130.0 * 130.0
            });
            if !already {
                make_cmd(sq)
            } else if garrison_ready {
                make_cmd(0)
            } else {
                return None;
            }
        } else {
            make_cmd(0)
        };

        let target_in_safe_ring = border_r <= 0.0 || tx.hypot(ty) >= border_r;
        let reinforce_cmd = if profile.uses_reinforce && (target_in_safe_ring || profile.prefer_border_camp) {
            view.live_squads.first().and_then(|&(sq, _, _, _)| {
                if view.reinforce_squad != Some(sq)
                    && (tx - view.own_zone.x).hypot(ty - view.own_zone.y) > 550.0
                {
                    Some(ClientMessage::ArmyCommand {
                        squad: sq,
                        mode: 2,
                        target_x: 0.0,
                        target_y: 0.0,
                    })
                } else {
                    None
                }
            })
        } else {
            None
        };

        Some((best_u.clamp(0.15, 0.95), cmd, reinforce_cmd))
    }

    fn eval_scout(
        &self,
        view: &BotView,
        profile: &BotProfile,
        scout_ang: &mut f32,
    ) -> Option<(f32, ClientMessage)> {
        let min_garrison = if profile.scout_barrack_only { 1 } else { 2 };
        if view.live_squads.is_empty() && view.garrison_count < min_garrison {
            return None;
        }
        let min_scout_r = if profile.prefer_border_camp || view.hq_lvl <= 1 {
            0.0
        } else if view.hq_lvl == 2 {
            self.config.world.ring1_radius - 60.0
        } else {
            self.config.world.ring2_radius - 60.0
        };
        let safe_red_fog = view
            .red_fog
            .iter()
            .copied()
            .find(|&(hx, hy, _)| hx.hypot(hy) >= min_scout_r);
        let safe_attractor = view
            .attractors
            .iter()
            .find(|a| a.x.hypot(a.y) >= min_scout_r);
        let safe_top3 = view
            .top3_positions
            .iter()
            .copied()
            .find(|&(_, tx, ty)| tx.hypot(ty) >= min_scout_r);

        let target: (f32, f32) = if profile.scout_barrack_only {
            // Fan Raiders to Beacons (incl. 20s telegraphs), red fog, and own ring to open drop vision
            if let Some(a) = safe_attractor {
                (a.x, a.y)
            } else if let Some((hx, hy, _)) = safe_red_fog {
                (hx, hy)
            } else if let Some((_, tx, ty)) = safe_top3 {
                (tx, ty)
            } else {
                let r = self.equilibrium_radius(view.own_zone.player_id).max(view.own_zone.radius + 320.0);
                *scout_ang = (*scout_ang + 0.85).rem_euclid(TAU);
                (scout_ang.cos() * r, scout_ang.sin() * r)
            }
        } else if profile.prefer_opportunist {
            if let Some(a) = safe_attractor {
                (a.x, a.y)
            } else if let Some((hx, hy, _)) = safe_red_fog {
                (hx, hy)
            } else if let Some((_, tx, ty)) = safe_top3 {
                (tx, ty)
            } else {
                let r = self.equilibrium_radius(view.own_zone.player_id).max(view.own_zone.radius + 320.0);
                *scout_ang = (*scout_ang + 1.15).rem_euclid(TAU);
                (scout_ang.cos() * r, scout_ang.sin() * r)
            }
        } else if let Some((hx, hy, _)) = safe_red_fog {
            (hx, hy)
        } else if let Some((_, tx, ty)) = safe_top3 {
            (tx, ty)
        } else {
            let r = self.equilibrium_radius(view.own_zone.player_id).max(view.own_zone.radius + 320.0);
            *scout_ang = (*scout_ang + 1.15).rem_euclid(TAU);
            (scout_ang.cos() * r, scout_ang.sin() * r)
        };

        let sq = if let Some(&(sid, _, cx, cy)) = view.live_squads.first() {
            let near = view.squad_orders.get(&sid).is_none_or(|o| {
                (cx - o.target_x).powi(2) + (cy - o.target_y).powi(2) <= 180.0 * 180.0
            });
            if !near {
                return None;
            }
            sid
        } else {
            0
        };

        Some((
            0.42,
            ClientMessage::ArmyCommand {
                squad: sq,
                mode: 1,
                target_x: target.0,
                target_y: target.1,
            },
        ))
    }

    /// Checks teleport clearance strictly against zones visible in `BotView` (zero hidden-info peeks).
    fn bot_tp_point_clear(&self, view: &BotView, tx: f32, ty: f32) -> bool {
        let clear = self.config.world.teleport_zone_clearance + 8.0;
        for &(_, ox, oy, or, _, _) in &view.visible_zones {
            let min_d = view.own_zone.radius + or + clear;
            if (tx - ox).powi(2) + (ty - oy).powi(2) < min_d * min_d {
                return false;
            }
        }
        true
    }
}
