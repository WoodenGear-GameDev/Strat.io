//! Доспавн и получение урона энергетических кристаллов (`docs/architecture.md` §5, §9).
//! Равномерное распределение по всей арене без коэффициентов по кольцам; `100%` награды добившему.

use std::collections::BTreeMap;

use crate::arena;
use crate::config::BalanceConfig;
use crate::world::{Crystal, CrystalState, PlayerBase};

const SPAWN_CANDIDATES: usize = 16;

/// По таймеру доспавнивает один кристалл в равномерной случайной точке вдали от баз и других кристаллов.
pub(crate) fn step_crystals(
    crystals: &mut CrystalState,
    bases: &BTreeMap<u32, PlayerBase>,
    dt_sec: f32,
    balance: &BalanceConfig,
    rng: &mut u64,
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

    let max_r = (balance.world.map_radius - cfg.large_radius - 20.0).max(100.0);
    let min_base_sq = cfg.min_dist_from_base * cfg.min_dist_from_base;
    let min_spacing_sq = cfg.min_spacing * cfg.min_spacing;
    let existing_pts: Vec<(f32, f32)> = crystals.items.iter().map(|c| (c.x, c.y)).collect();

    let Some((x, y)) = arena::best_of_k_in_annulus(
        0.0,
        max_r,
        SPAWN_CANDIDATES,
        &existing_pts,
        min_spacing_sq,
        |cx, cy| {
            bases
                .values()
                .any(|b| (b.x - cx).powi(2) + (b.y - cy).powi(2) < min_base_sq)
        },
        rng,
    ) else {
        return;
    };

    let is_large = arena::next_unit_f32(rng) < cfg.large_chance;
    let id = crystals.next_id;
    crystals.next_id += 1;
    crystals.items.push(Crystal::new(id, x, y, is_large, balance));
}

/// Применяет урон от единой боевой фазы к кристаллу `crystal_id`.
pub(crate) fn apply_crystal_damage(crystals: &mut [Crystal], crystal_id: u32, raw_damage: f32) {
    let Some(crystal) = crystals.iter_mut().find(|c| c.id == crystal_id) else {
        return;
    };
    if crystal.hp <= 0.0 || raw_damage <= 0.0 {
        return;
    }
    crystal.hp = (crystal.hp - raw_damage).max(0.0);
}
