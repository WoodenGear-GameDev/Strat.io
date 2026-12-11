//! Модели мира, идентификаторов и состояния арены (`docs/architecture.md` §5).

pub mod ids;
pub mod state;

pub use ids::{BuildingKind, BuildingMode, DroneKind, EntityId, HexSlot, ParticipantId, SquadTarget};
pub use state::WorldState;
