//! Боевая система Stratio: `hitscan` (3 режима Турели + Стрелок), контактный бой с отдачей,
//! выбор цели по приоритетам, разрушения, каскад и смерть Ядра.
//! Опирается на docs/architecture.md §6–§8.

mod destroy;
mod hitscan;
mod los;
mod melee;
mod state;
mod targeting;

pub use destroy::{GameOverEvent, RedFogSpot, resolve_destructions, retarget_attackers};
pub use hitscan::{HitAttribution, HitscanShotEvent, step_hitscan};
pub use melee::{MeleeHitEvent, step_melee};
pub use state::{
    BaseShield, CombatState, CoreEvent, DamageSource, PlayerCombat, set_manual_focus,
};
pub use targeting::{TargetSlot, building_world_pos, pick_aggro_target};
