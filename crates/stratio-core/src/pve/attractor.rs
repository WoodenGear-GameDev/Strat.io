//! Цикл спавна и телеграфов разрушаемых PvE-Аттракторов (`docs/architecture.md` §9).

use std::collections::BTreeMap;

use crate::arena;
use crate::config::{AttractorConfig, BalanceConfig};
use crate::world::{Attractor, AttractorState, PlayerBase};

const SPAWN_CANDIDATES: usize = 16;

/// Тикает телеграфы активных Аттракторов и при готовности спавнит новый Аттрактор.
pub(crate) fn step_attractors(
    attractors: &mut AttractorState,
    bases: &BTreeMap<u32, PlayerBase>,
    dt_sec: f32,
    balance: &BalanceConfig,
    rng: &mut u64,
) {
    for attr in &mut attractors.items {
        attr.step_telegraph(dt_sec);
    }

    let max_by_ring = balance.pve.attractor.max_by_ring;
    let mut count_in_ring = [0usize; 2];
    for attr in &attractors.items {
        count_in_ring[AttractorConfig::slot_index(attr.ring)] += 1;
    }

    // Раздельные таймеры для Кольца 2 (слот 0, `ring = 1`) и Кольца 3 (слот 1, `ring = 2`).
    let mut ready_slots = Vec::new();
    for slot in 0..2 {
        if count_in_ring[slot] >= max_by_ring[slot] {
            continue;
        }
        attractors.spawn_timers_sec[slot] -= dt_sec;
        if attractors.spawn_timers_sec[slot] <= 0.0 {
            ready_slots.push(slot);
        }
    }
    if ready_slots.is_empty() {
        return;
    }

    let mut occupied: Vec<(f32, f32)> = Vec::with_capacity(bases.len() + attractors.items.len());
    occupied.extend(bases.values().map(|b| (b.x, b.y)));
    occupied.extend(attractors.items.iter().map(|a| (a.x, a.y)));

    for slot in ready_slots {
        let ring = (slot + 1) as u8;
        let (min_r, max_r) = ring_radial_bounds(ring, balance);
        let (x, y) = arena::best_of_k_in_annulus(
            min_r,
            max_r,
            SPAWN_CANDIDATES,
            &occupied,
            0.0,
            |_, _| false,
            rng,
        )
        .unwrap_or((min_r, 0.0));

        let id = attractors.next_id;
        attractors.next_id += 1;
        attractors.items.push(Attractor::new(id, ring, x, y, balance));
        occupied.push((x, y));
        attractors.spawn_timers_sec[slot] = balance.pve.attractor.spawn_interval_sec;
    }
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
}

fn ring_radial_bounds(ring: u8, balance: &BalanceConfig) -> (f32, f32) {
    let w = &balance.world;
    let pad = balance.pve.attractor.border_margin + balance.pve.attractor.radius;
    if ring <= 1 {
        (w.ring1_radius + pad, (w.ring2_radius - pad).max(w.ring1_radius + pad))
    } else {
        (w.ring2_radius + pad, (w.map_radius - pad).max(w.ring2_radius + pad))
    }
}
