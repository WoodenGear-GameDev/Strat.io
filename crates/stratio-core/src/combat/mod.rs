//! Боевая система Stratio: `hitscan` (3 режима Турели + Стрелок),
//! контактный бой, разрушения, каскад и смерть Ядра (`docs/architecture.md` §6–§8).

mod destroy;
mod hitscan;
mod melee;

use crate::world::RedFogSpot;

/// Радиус слияния боевых попаданий в одно пятно «красного тумана» на миникарте (`px`).
const COMBAT_HEAT_CLUSTER_RADIUS: f32 = 320.0;
/// Максимальное число одновременных пятен «красного тумана» на миникарте.
const COMBAT_HEAT_MAX_SPOTS: usize = 16;
/// Время жизни одного пятна «красного тумана» без новых попаданий (`с`).
const COMBAT_HEAT_TTL_SEC: f32 = 7.5;

pub(crate) use destroy::resolve_destructions;
pub use hitscan::{HitAttribution, StaticDamageHit};
pub(crate) use hitscan::{HitTarget, step_hitscan};
pub(crate) use melee::step_melee;

/// Обновляет и записывает пятна «красного тумана» по боевым попаданиям (без кристаллов).
pub(crate) fn step_red_fog(
    spots: &mut Vec<RedFogSpot>,
    hits: &[HitAttribution],
    dt_sec: f32,
) {
    spots.retain_mut(|spot| {
        spot.ttl_sec -= dt_sec;
        spot.ttl_sec > 0.0
    });

    'hit: for hit in hits {
        for spot in spots.iter_mut() {
            if (spot.x - hit.x).hypot(spot.y - hit.y) <= COMBAT_HEAT_CLUSTER_RADIUS {
                spot.x = spot.x * 0.7 + hit.x * 0.3;
                spot.y = spot.y * 0.7 + hit.y * 0.3;
                spot.ttl_sec = COMBAT_HEAT_TTL_SEC;
                continue 'hit;
            }
        }
        if spots.len() < COMBAT_HEAT_MAX_SPOTS {
            spots.push(RedFogSpot {
                x: hit.x,
                y: hit.y,
                ttl_sec: COMBAT_HEAT_TTL_SEC,
            });
        }
    }
}
