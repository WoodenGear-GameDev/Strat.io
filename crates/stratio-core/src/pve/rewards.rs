//! Общие правила прямых PvE-наград без орбов (`75% / 25%` при пороге `>= 15%`) и награды Улья.

use std::collections::BTreeMap;

use crate::building;
use crate::combat::{HiveHqKill, HiveModuleKill};
use crate::config::BalanceConfig;
use crate::types::BuildingKind;
use crate::world::PlayerBase;

/// Итоговая прямая награда одного участника за уничтожение PvE-цели.
pub(super) struct PveRewardPayout {
    pub player_id: u32,
    pub energy: f32,
    pub essence: f32,
    pub score: f32,
}

/// Делит суммарную PvE-награду (`75%` пропорционально урону `>= 15%` max HP, `25%` добившему).
pub(super) fn split_pve_reward(
    damage_by_player: &BTreeMap<u32, f32>,
    last_hitter_id: Option<u32>,
    max_hp: f32,
    total_energy: f32,
    total_essence: f32,
    total_score: f32,
    balance: &BalanceConfig,
) -> Vec<PveRewardPayout> {
    let pve = &balance.pve;
    let min_damage = max_hp.max(1.0) * pve.min_damage_share_threshold;

    let mut qualified_sum = 0.0f32;
    let mut qualified: Vec<(u32, f32)> = Vec::new();
    for (&player_id, &damage) in damage_by_player {
        if damage >= min_damage {
            qualified.push((player_id, damage));
            qualified_sum += damage;
        }
    }

    let mut shares: BTreeMap<u32, f32> = BTreeMap::new();
    if qualified_sum > 0.0 {
        for (player_id, damage) in qualified {
            let share = (damage / qualified_sum) * pve.damage_share_ratio;
            *shares.entry(player_id).or_insert(0.0) += share;
        }
        if let Some(killer_id) = last_hitter_id {
            *shares.entry(killer_id).or_insert(0.0) += pve.last_hit_share_ratio;
        }
    } else if let Some(killer_id) = last_hitter_id {
        shares.insert(killer_id, 1.0);
    }

    let mut payouts: Vec<PveRewardPayout> = shares
        .into_iter()
        .map(|(player_id, share)| PveRewardPayout {
            player_id,
            energy: total_energy * share,
            essence: total_essence * share,
            score: total_score * share,
        })
        .collect();
    payouts.sort_by_key(|p| p.player_id);
    payouts
}

/// Начисляет PvE-награды за разрушенные в этом тике модули и Ядра Улья (вызывается из `tick.rs`).
pub(crate) fn apply_hive_kill_rewards(
    bases: &mut BTreeMap<u32, PlayerBase>,
    module_kills: &[HiveModuleKill],
    hq_kills: &[HiveHqKill],
    balance: &BalanceConfig,
) {
    let cfg = &balance.pve.hive;
    for kill in module_kills {
        if let Some(killer) = bases.get_mut(&kill.killer_id) {
            if kill.kind == BuildingKind::Generator {
                killer.economy.add_essence(cfg.generator_essence_reward);
            }
            killer.score += cfg.module_score_reward;
            killer.buildings_destroyed += 1;
        }
    }

    for kill in hq_kills {
        let hq_max_hp = balance.buildings.level(BuildingKind::Hq, kill.hq_level).hp;
        let payouts = split_pve_reward(
            &kill.damage_by_player,
            kill.killer_id,
            hq_max_hp,
            cfg.hq_energy_reward,
            cfg.hq_essence_reward,
            cfg.hq_score_reward,
            balance,
        );
        for payout in payouts {
            if let Some(recipient) = bases.get_mut(&payout.player_id) {
                let cap =
                    building::effective_energy_cap(&recipient.grid, recipient.is_hive(), balance);
                recipient.economy.add_energy(payout.energy, cap);
                recipient.economy.add_essence(payout.essence);
                recipient.score += payout.score;
            }
        }
        if let Some(kid) = kill.killer_id
            && let Some(killer) = bases.get_mut(&kid)
        {
            killer.kills += 1;
            killer.buildings_destroyed += 1;
        }
    }
}
