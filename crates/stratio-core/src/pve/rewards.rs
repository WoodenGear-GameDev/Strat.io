//! Общие правила прямых PvE-наград без орбов (`75% / 25%` при пороге `>= 15%`) и награды Улья.

use std::collections::BTreeMap;

use crate::combat::{HiveHqKill, HiveModuleKill};
use crate::config::BalanceConfig;
use crate::types::BuildingKind;
use crate::world::{PlayerBase, RewardBurstEvent};

/// Делит и сразу начисляет PvE-награду (`75%` пропорционально урону `>= 15%` max HP, `25%` добившему).
#[allow(clippy::too_many_arguments)]
pub(super) fn distribute_pve_reward(
    bases: &mut BTreeMap<u32, PlayerBase>,
    bursts: &mut Vec<RewardBurstEvent>,
    x: f32,
    y: f32,
    damage_by_player: &BTreeMap<u32, f32>,
    last_hitter_id: Option<u32>,
    max_hp: f32,
    total_energy: f32,
    total_essence: f32,
    total_score: f32,
    balance: &BalanceConfig,
) {
    let pve = &balance.pve;
    let min_damage = max_hp.max(1.0) * pve.min_damage_share_threshold;
    let qualified_sum: f32 = damage_by_player
        .values()
        .copied()
        .filter(|&d| d >= min_damage)
        .sum();

    let mut shares: BTreeMap<u32, f32> = BTreeMap::new();
    if qualified_sum > 0.0 {
        for (&player_id, &damage) in damage_by_player {
            if damage >= min_damage {
                *shares.entry(player_id).or_insert(0.0) +=
                    (damage / qualified_sum) * pve.damage_share_ratio;
            }
        }
        if let Some(killer_id) = last_hitter_id {
            *shares.entry(killer_id).or_insert(0.0) += pve.last_hit_share_ratio;
        }
    } else if let Some(killer_id) = last_hitter_id {
        shares.insert(killer_id, 1.0);
    }

    for (player_id, share) in shares {
        if let Some(recipient) = bases.get_mut(&player_id) {
            recipient.grant_reward(
                x,
                y,
                total_energy * share,
                total_essence * share,
                total_score * share,
                bursts,
            );
        }
    }
}

/// Начисляет PvE-награды за разрушенные в этом тике модули и Ядра Улья (вызывается из `tick.rs`).
pub(crate) fn apply_hive_kill_rewards(
    bases: &mut BTreeMap<u32, PlayerBase>,
    bursts: &mut Vec<RewardBurstEvent>,
    module_kills: &[HiveModuleKill],
    hq_kills: &[HiveHqKill],
    balance: &BalanceConfig,
) {
    let cfg = &balance.pve.hive;
    for kill in module_kills {
        if let Some(killer) = bases.get_mut(&kill.killer_id) {
            let essence = if kill.kind == BuildingKind::Generator {
                cfg.generator_essence_reward
            } else {
                0.0
            };
            killer.grant_reward(kill.x, kill.y, 0.0, essence, cfg.module_score_reward, bursts);
            killer.buildings_destroyed += 1;
        }
    }

    for kill in hq_kills {
        let hq_max_hp = balance.buildings.level(BuildingKind::Hq, kill.hq_level).hp;
        distribute_pve_reward(
            bases,
            bursts,
            kill.x,
            kill.y,
            &kill.damage_by_player,
            kill.killer_id,
            hq_max_hp,
            cfg.hq_energy_reward,
            cfg.hq_essence_reward,
            cfg.hq_score_reward,
            balance,
        );
        if let Some(kid) = kill.killer_id
            && let Some(killer) = bases.get_mut(&kid)
        {
            killer.kills += 1;
            killer.buildings_destroyed += 1;
        }
    }
}
