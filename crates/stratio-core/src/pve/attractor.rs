//! Цикл спавна и телеграфов разрушаемых PvE-Аттракторов (`docs/architecture.md` §9).

use std::collections::BTreeMap;
use std::f32::consts::TAU;

use crate::arena;
use crate::config::BalanceConfig;
use crate::world::{self, Attractor, AttractorState, PlayerBase, RewardBurstEvent};

use super::rewards;

const SPAWN_CANDIDATES: usize = 16;
const ATTRACTOR_SALT: u64 = 0x1319_8A2E_0370_7344;
const ATTRACTOR_POS_SALT: u64 = 0xA409_3822_299F_31D0;

/// Тикает телеграфы активных Аттракторов и при готовности спавнит новый Аттрактор.
pub(crate) fn step_attractors(
    attractors: &mut AttractorState,
    tick: u32,
    bases: &BTreeMap<u32, PlayerBase>,
    dt_sec: f32,
    balance: &BalanceConfig,
) {
    for attr in &mut attractors.items {
        attr.step_telegraph(dt_sec);
    }

    if attractors.items.len() >= balance.pve.attractor.max_active {
        return;
    }

    attractors.spawn_timer_sec -= dt_sec;
    if attractors.spawn_timer_sec > 0.0 {
        return;
    }

    let mut players_in_ring = [0usize; 3];
    let mut occupied: Vec<(f32, f32)> = Vec::with_capacity(bases.len() + attractors.items.len());
    for base in bases.values() {
        let ring_idx = arena::ring_index_at(base.x, base.y, balance) as usize;
        players_in_ring[ring_idx] += 1;
        occupied.push((base.x, base.y));
    }

    let mut has_attractor = [false; 3];
    for attr in &attractors.items {
        has_attractor[(attr.ring.min(2)) as usize] = true;
        occupied.push((attr.x, attr.y));
    }

    let event_key = ((tick as u64) << 32) | (attractors.next_id as u64);
    let ring_seed = world::mix_seed(attractors.world_seed ^ ATTRACTOR_SALT ^ event_key);
    let pos_seed = world::mix_seed(ring_seed ^ ATTRACTOR_POS_SALT);
    let ring = pick_spawn_ring(players_in_ring, has_attractor, ring_seed);
    let (x, y) = pick_spawn_position(ring, &occupied, balance, pos_seed);

    let id = attractors.next_id;
    attractors.next_id += 1;
    attractors.items.push(Attractor::new(id, ring, x, y, balance));
    attractors.spawn_timer_sec = balance.pve.attractor.spawn_interval_sec;
}

/// Применяет урон от единой боевой фазы к Аттрактору `attractor_id`, фиксируя вклад в награду.
pub(crate) fn apply_attractor_damage(
    attractors: &mut [Attractor],
    attractor_id: u32,
    attacker_id: u32,
    raw_damage: f32,
) {
    let Some(attr) = attractors.iter_mut().find(|a| a.id == attractor_id) else {
        return;
    };
    if !attr.is_active() || raw_damage <= 0.0 {
        return;
    }
    let dealt = raw_damage.min(attr.hp);
    attr.hp = (attr.hp - dealt).max(0.0);
    *attr.damage_by_player.entry(attacker_id).or_insert(0.0) += dealt;
    attr.last_hitter_id = Some(attacker_id);
}

/// Выдаёт прямые PvE-награды (`75% / 25%`) за разрушенные Аттракторы и удаляет их с арены.
pub(crate) fn resolve_destroyed_attractors(
    bases: &mut BTreeMap<u32, PlayerBase>,
    bursts: &mut Vec<RewardBurstEvent>,
    attractors: &mut Vec<Attractor>,
    balance: &BalanceConfig,
) {
    let cfg = &balance.pve.attractor;
    for attr in attractors.iter() {
        if attr.hp > 0.0 {
            continue;
        }
        let ring_idx = (attr.ring.min(2)) as usize;
        rewards::distribute_pve_reward(
            bases,
            bursts,
            attr.x,
            attr.y,
            &attr.damage_by_player,
            attr.last_hitter_id,
            attr.max_hp,
            cfg.energy_by_ring[ring_idx],
            cfg.essence_by_ring[ring_idx],
            cfg.score_by_ring[ring_idx],
            balance,
        );
    }
    attractors.retain(|a| a.hp > 0.0);
}

fn pick_spawn_ring(players_in_ring: [usize; 3], has_attractor: [bool; 3], seed: u64) -> u8 {
    let free_with_players = std::array::from_fn(|i| if has_attractor[i] { 0 } else { players_in_ring[i] });
    let free_rings = std::array::from_fn(|i| usize::from(!has_attractor[i]));
    let weights = [free_with_players, players_in_ring, free_rings, [1, 1, 1]]
        .into_iter()
        .find(|w| w.iter().sum::<usize>() > 0)
        .unwrap_or([1, 1, 1]);
    pick_weighted_ring(weights, seed)
}

fn pick_spawn_position(
    ring: u8,
    occupied: &[(f32, f32)],
    balance: &BalanceConfig,
    mut seed: u64,
) -> (f32, f32) {
    let (min_r, max_r) = ring_radial_bounds(ring, balance);
    let mut best_pos = (min_r, 0.0);
    let mut best_min_dist_sq = -1.0f32;

    for _ in 0..SPAWN_CANDIDATES {
        let u_r = world::next_unit_f32(&mut seed);
        let u_angle = world::next_unit_f32(&mut seed);
        let r_sq = min_r * min_r + u_r * (max_r * max_r - min_r * min_r);
        let r = r_sq.sqrt();
        let angle = u_angle * TAU;
        let x = r * angle.cos();
        let y = r * angle.sin();

        let min_dist_sq = occupied
            .iter()
            .map(|&(ox, oy)| (x - ox).powi(2) + (y - oy).powi(2))
            .fold(f32::INFINITY, f32::min);

        if min_dist_sq > best_min_dist_sq {
            best_min_dist_sq = min_dist_sq;
            best_pos = (x, y);
        }
    }
    best_pos
}

fn ring_radial_bounds(ring: u8, balance: &BalanceConfig) -> (f32, f32) {
    let w = &balance.world;
    let pad = w.ring_margin + balance.pve.attractor.radius;
    match ring {
        0 => (w.spawn_min_radius, (w.ring1_radius - pad).max(w.spawn_min_radius)),
        1 => (w.ring1_radius + pad, (w.ring2_radius - pad).max(w.ring1_radius + pad)),
        _ => (w.ring2_radius + pad, (w.map_radius - pad).max(w.ring2_radius + pad)),
    }
}

fn pick_weighted_ring(weights: [usize; 3], mut seed: u64) -> u8 {
    let total: usize = weights.iter().sum();
    let mut roll = (world::next_u64(&mut seed) as usize) % total.max(1);
    for (idx, &w) in weights.iter().enumerate() {
        if w == 0 {
            continue;
        }
        if roll < w {
            return idx as u8;
        }
        roll -= w;
    }
    0
}
