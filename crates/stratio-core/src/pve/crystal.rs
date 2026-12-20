//! Доспавн, получение урона и разрушение энергетических кристаллов (`docs/architecture.md` §5, §9).
//! Равномерное распределение по всей арене без коэффициентов по кольцам; `100%` награды добившему.

use std::collections::BTreeMap;
use std::f32::consts::TAU;

use crate::config::BalanceConfig;
use crate::world::{self, Crystal, CrystalState, PlayerBase, RewardBurstEvent};

const SPAWN_CANDIDATES: usize = 16;
const CRYSTAL_SALT: u64 = 0xBE54_66CF_34E9_0C6C;

/// По таймеру доспавнивает один кристалл в равномерной случайной точке вдали от баз и других кристаллов.
pub(crate) fn step_crystals(
    crystals: &mut CrystalState,
    tick: u32,
    bases: &BTreeMap<u32, PlayerBase>,
    dt_sec: f32,
    balance: &BalanceConfig,
) {
    let cfg = &balance.pve.crystal;
    if crystals.items.len() >= cfg.max_active {
        return;
    }

    crystals.spawn_timer_sec -= dt_sec;
    if crystals.spawn_timer_sec > 0.0 {
        return;
    }
    crystals.spawn_timer_sec = cfg.spawn_interval_sec;

    let event_key = ((tick as u64) << 32) | (crystals.next_id as u64);
    let mut seed = world::mix_seed(crystals.world_seed ^ CRYSTAL_SALT ^ event_key);
    let Some((x, y)) = pick_crystal_position(bases, &crystals.items, balance, &mut seed) else {
        return;
    };

    let is_large = world::next_unit_f32(&mut seed) < cfg.large_chance;
    let id = crystals.next_id;
    crystals.next_id += 1;
    crystals.items.push(Crystal::new(id, x, y, is_large, balance));
}

/// Применяет урон от единой боевой фазы к кристаллу `crystal_id` и фиксирует последнего атакующего.
pub(crate) fn apply_crystal_damage(
    crystals: &mut [Crystal],
    crystal_id: u32,
    attacker_id: u32,
    raw_damage: f32,
) {
    let Some(crystal) = crystals.iter_mut().find(|c| c.id == crystal_id) else {
        return;
    };
    if crystal.hp <= 0.0 || raw_damage <= 0.0 {
        return;
    }
    crystal.hp = (crystal.hp - raw_damage).max(0.0);
    crystal.last_hitter_id = Some(attacker_id);
}

/// Начисляет `100%` Энергии (сверх лимита) и очков добившему за разрушенные кристаллы и удаляет их.
pub(crate) fn resolve_destroyed_crystals(
    bases: &mut BTreeMap<u32, PlayerBase>,
    bursts: &mut Vec<RewardBurstEvent>,
    crystals: &mut Vec<Crystal>,
    balance: &BalanceConfig,
) {
    let cfg = &balance.pve.crystal;
    for crystal in crystals.iter() {
        if crystal.hp > 0.0 {
            continue;
        }
        let Some(killer_id) = crystal.last_hitter_id else {
            continue;
        };
        if let Some(killer) = bases.get_mut(&killer_id) {
            let (energy, score) = if crystal.is_large {
                (cfg.large_energy, cfg.large_score)
            } else {
                (cfg.small_energy, cfg.small_score)
            };
            killer.grant_reward(crystal.x, crystal.y, energy, 0.0, score, bursts);
        }
    }
    crystals.retain(|c| c.hp > 0.0);
}

fn pick_crystal_position(
    bases: &BTreeMap<u32, PlayerBase>,
    existing: &[Crystal],
    balance: &BalanceConfig,
    seed: &mut u64,
) -> Option<(f32, f32)> {
    let cfg = &balance.pve.crystal;
    let max_r = (balance.world.map_radius - cfg.large_radius - 20.0).max(100.0);
    let min_base_sq = cfg.min_dist_from_base * cfg.min_dist_from_base;
    let min_spacing_sq = cfg.min_spacing * cfg.min_spacing;

    let mut best: Option<((f32, f32), f32)> = None;
    for _ in 0..SPAWN_CANDIDATES {
        // Равномерное распределение по площади круга: `r = sqrt(u) * max_r`.
        let r = world::next_unit_f32(seed).sqrt() * max_r;
        let angle = world::next_unit_f32(seed) * TAU;
        let x = r * angle.cos();
        let y = r * angle.sin();

        let near_base = bases
            .values()
            .any(|b| (b.x - x).powi(2) + (b.y - y).powi(2) < min_base_sq);
        if near_base {
            continue;
        }
        // Best-Candidate: выбираем самую «пустую» точку (максимальное расстояние до ближайшего кристалла).
        let nearest_sq = existing
            .iter()
            .map(|c| (c.x - x).powi(2) + (c.y - y).powi(2))
            .fold(f32::MAX, f32::min);
        if nearest_sq < min_spacing_sq {
            continue;
        }
        if best.is_none_or(|(_, best_sq)| nearest_sq > best_sq) {
            best = Some(((x, y), nearest_sq));
        }
    }
    best.map(|(pos, _)| pos)
}
