//! Общие правила расчёта прямых PvE-наград без орбов (`docs/architecture.md` §9).
//! Используется при разрушении Аттракторов и Ядра Улья: `75%` награды делится
//! пропорционально урону среди участников с вкладом `>= 15%` от `max_hp`,
//! а `25%` уходит добившему (если порог никто не набрал — `100%` добившему).

use std::collections::BTreeMap;

use crate::config::BalanceConfig;

/// Итоговая прямая награда одного участника за уничтожение PvE-цели.
pub struct PveRewardPayout {
    pub player_id: u32,
    pub energy: f32,
    pub essence: f32,
    pub score: f32,
}

/// Делит суммарную PvE-награду (`total_energy`, `total_essence`, `total_score`) между
/// участниками по их вкладу урона `damage_by_player` и автору последнего удара `last_hitter_id`.
/// Все коэффициенты (`0.75`, `0.25`, порог `0.15`) читаются из `balance.pve`.
pub fn split_pve_reward(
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

    // 1. Отбираем участников, преодолевших порог вклада (`>= 15%` от `max_hp`), и суммируем их урон.
    let mut qualified_sum = 0.0f32;
    let mut qualified: Vec<(u32, f32)> = Vec::new();
    for (&player_id, &damage) in damage_by_player {
        if damage >= min_damage {
            qualified.push((player_id, damage));
            qualified_sum += damage;
        }
    }

    // 2. Собираем итоговую долю (`0.0..=1.0`) каждого получателя в общую карту `shares`.
    let mut shares: BTreeMap<u32, f32> = BTreeMap::new();
    if qualified_sum > 0.0 {
        for (player_id, damage) in qualified {
            let share = (damage / qualified_sum) * pve.damage_share_ratio;
            *shares.entry(player_id).or_insert(0.0) += share;
        }
        if let Some(killer_id) = last_hitter_id {
            // Если добивший уже попал в `qualified`, его доли складываются; если нет — он получит ровно 25%.
            *shares.entry(killer_id).or_insert(0.0) += pve.last_hit_share_ratio;
        }
    } else if let Some(killer_id) = last_hitter_id {
        // Порог 15% никто не набрал (например, урон размазался по 10 игрокам) — 100% уходит добившему.
        shares.insert(killer_id, 1.0);
    }

    // 3. Переводим доли в конкретные выплаты и сортируем по `player_id` для детерминированного порядка.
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
