//! Физическое выталкивание вражеских дронов из активных щитов баз (`zone_radius + 18`).

use std::collections::BTreeMap;

use crate::arena;
use crate::config::BalanceConfig;
use crate::world::{Drone, PlayerBase};

/// Выталкивает всех вражеских дронов из активных щитов баз.
pub(crate) fn push_drones_out_of_shields(
    bases: &BTreeMap<u32, PlayerBase>,
    drones: &mut [Drone],
    balance: &BalanceConfig,
) {
    let extra = balance.world.shield_push_extra_radius;
    let map_radius = balance.world.map_radius;

    for base in bases.values() {
        if !base.combat.has_shield() {
            continue;
        }
        let shield_r = arena::zone_radius(base.grid.hq_level(), balance) + extra;

        for d in drones.iter_mut() {
            if d.hp <= 0.0 || d.owner_id == base.id {
                continue;
            }

            let dr = balance.drones.spec(d.kind).radius;
            let min_dist = shield_r + dr;
            let Some((nx, ny, _)) = arena::circle_overlap(d.x, d.y, base.x, base.y, min_dist)
            else {
                continue;
            };

            d.x = base.x + nx * (min_dist + 1.0);
            d.y = base.y + ny * (min_dist + 1.0);

            // Повторный кламп, чтобы щит у края Кольца 3 не вытолкнул дрона за арену.
            let max_r = (map_radius - dr).max(1.0);
            (d.x, d.y) = arena::clamp_to_radius(d.x, d.y, max_r);
        }
    }
}
