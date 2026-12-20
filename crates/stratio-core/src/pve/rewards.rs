//! Общие правила прямых PvE-наград без орбов (`75% / 25%` при пороге `>= 15%`).

use std::collections::BTreeMap;

use crate::config::BalanceConfig;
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
