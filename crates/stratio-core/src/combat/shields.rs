//! Физическое выталкивание вражеских дронов из активных щитов баз (`zone_radius + 18`).
//! Опирается на docs/architecture.md §7:
//! - дроны системного Улья игнорируют щиты (анти-абуз Генераторов в Кольце 1);
//! - вектор отдачи отражается корректно (`(-dot).max(0.0)`) с последующим клампом к арене.

use std::collections::BTreeMap;

use crate::arena;
use crate::config::BalanceConfig;
use crate::world::{Drone, PlayerBase};

/// Выталкивает всех вражеских дронов (кроме дронов Улья) из активных щитов баз.
pub(crate) fn push_drones_out_of_shields(
    bases: &BTreeMap<u32, PlayerBase>,
    drones: &mut [Drone],
    balance: &BalanceConfig,
) {
    let extra = balance.world.shield_push_extra_radius;
    let impulse = balance.world.shield_push_impulse;
    let reflect = balance.world.shield_reflect_mult;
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
            // По docs/architecture.md §7 дроны Улья пробивают спавн-щит и щит апа Ядра.
            if bases.get(&d.owner_id).is_some_and(|owner| owner.is_hive()) {
                continue;
            }

            let dr = balance.drones.spec(d.kind).radius;
            let min_dist = shield_r + dr;
            let dx = d.x - base.x;
            let dy = d.y - base.y;
            let dist = dx.hypot(dy);
            if dist >= min_dist {
                continue;
            }

            let (nx, ny) = if dist > 1e-3 {
                (dx / dist, dy / dist)
            } else {
                (1.0, 0.0)
            };
            d.x = base.x + nx * (min_dist + 1.0);
            d.y = base.y + ny * (min_dist + 1.0);

            // Нормаль `(nx, ny)` направлена наружу; составляющая внутрь щита — это `-(v · n)`.
            let inward = (-(d.recoil_vx * nx + d.recoil_vy * ny)).max(0.0);
            let push_v = impulse + inward * reflect;
            d.recoil_vx = nx * push_v;
            d.recoil_vy = ny * push_v;

            // Повторный кламп, чтобы щит у края Кольца 3 не вытолкнул дрона за арену.
            let max_r = (map_radius - dr).max(1.0);
            let r = d.x.hypot(d.y);
            if r > max_r {
                let scale = max_r / r;
                d.x *= scale;
                d.y *= scale;
            }
        }
    }
}
