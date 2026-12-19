//! Состояние мира комнаты, сущности и спавн по спирали подсолнуха (`docs/architecture.md` §5, §7).
//! Уровень данных: не импортирует ни одну доменную систему (`movement`, `drone`, `combat`, `pve`, `ai`, `tick`).

mod entities;
mod spawn;
mod state;

pub use entities::{
    Attractor, AttractorState, BaseMotion, BaseShield, CombatState, CoreEvent, Crystal,
    CrystalState, DamageSource, Drone, DroneState, DronesState, GameOverEvent, HitscanShotEvent,
    MeleeHitEvent, PlayerCombat, RedFogSpot, RewardBurstEvent, RewardKind, SquadOrder, SquadState,
    SquadTarget,
};
pub use state::{PlayerBase, RoomAction, WorldState, mix_seed, next_u64, next_unit_f32};
