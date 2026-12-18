//! Боевая система Stratio: выталкивание из щитов, `hitscan` (3 режима Турели + Стрелок),
//! контактный бой с отдачей, разрушения, каскад и смерть Ядра (`docs/architecture.md` §6–§8).
//! Не зависит от `pve/` — награды за уничтожение Улья возвращаются в `DestroyOutcome`.

mod destroy;
mod hitscan;
mod melee;
mod shields;

pub(crate) use destroy::{
    HiveHqKill, HiveModuleKill, resolve_destructions, retarget_attackers,
};
pub use hitscan::HitAttribution;
pub(crate) use hitscan::{
    apply_turret_splash, emit_damage_dealt, step_hitscan, turret_damage_source,
};
pub(crate) use melee::{apply_melee_static_recoil, melee_damage_source, step_melee};
pub(crate) use shields::push_drones_out_of_shields;
