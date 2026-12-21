//! Боевая система Stratio: выталкивание из щитов, `hitscan` (3 режима Турели + Стрелок),
//! контактный бой, разрушения, каскад и смерть Ядра (`docs/architecture.md` §6–§8).

mod destroy;
mod hitscan;
mod melee;
mod shields;

use crate::config::BalanceConfig;
use crate::world::RedFogSpot;

pub(crate) use destroy::resolve_destructions;
pub use hitscan::{HitAttribution, StaticDamageHit};
pub(crate) use hitscan::{HitTarget, step_hitscan};
pub(crate) use melee::step_melee;
pub(crate) use shields::push_drones_out_of_shields;

/// Обновляет и записывает пятна «красного тумана» по боевым попаданиям (без кристаллов).
pub(crate) fn step_red_fog(
    spots: &mut Vec<RedFogSpot>,
    hits: &[HitAttribution],
    dt_sec: f32,
    balance: &BalanceConfig,
) {
    spots.retain_mut(|spot| {
        spot.ttl_sec -= dt_sec;
        spot.ttl_sec > 0.0
    });
    let cluster_r = balance.combat.combat_heat_cluster_radius;
    let ttl = balance.combat.combat_heat_ttl_sec;
    let max_spots = balance.combat.combat_heat_max_spots;

    'hit: for hit in hits {
        for spot in spots.iter_mut() {
            if (spot.x - hit.x).hypot(spot.y - hit.y) <= cluster_r {
                spot.x = spot.x * 0.7 + hit.x * 0.3;
                spot.y = spot.y * 0.7 + hit.y * 0.3;
                spot.ttl_sec = ttl;
                continue 'hit;
            }
        }
        if spots.len() < max_spots {
            spots.push(RedFogSpot {
                x: hit.x,
                y: hit.y,
                ttl_sec: ttl,
            });
        }
    }
}
