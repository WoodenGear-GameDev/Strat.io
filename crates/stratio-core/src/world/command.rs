//! Единый контракт игровых команд `GameCommand` для ИИ и системного Улья.
//! Опирается на docs/architecture.md §9: Улей и боты действуют строго через те же правила
//! `building::*`, `movement::*`, `combat::*` и `DronesState`, что и живые игроки.

use crate::building::{self, BuildingKind, SlotId, TurretMode};
use crate::combat;
use crate::config::BalanceConfig;
use crate::drone::DroneKind;
use crate::movement;

use super::state::WorldState;

/// Игровая команда участника (Улья или бота), исполняемая в Фазе 1 тика.
#[derive(Clone, Copy)]
pub enum GameCommand {
    Build {
        slot: SlotId,
        kind: BuildingKind,
    },
    Upgrade {
        slot: SlotId,
    },
    Repair {
        slot: SlotId,
    },
    Sell {
        slot: SlotId,
    },
    SetBarracksMode {
        slot: SlotId,
        paused: bool,
        drone_kind: DroneKind,
    },
    SetTurretMode {
        slot: SlotId,
        mode: TurretMode,
    },
    SquadOrderPoint {
        x: f32,
        y: f32,
    },
    SquadOrderEntity {
        target_player_id: u32,
        slot: SlotId,
    },
    SquadRecallHome,
    SquadSetAutoReinforce {
        enabled: bool,
    },
    BaseMove {
        x: f32,
        y: f32,
    },
    BaseTeleport {
        x: f32,
        y: f32,
    },
    SetFocus {
        target_player_id: u32,
        slot: SlotId,
    },
    ClearFocus,
}

/// Исполняет одну команду `GameCommand` от имени участника `player_id`.
/// Возвращает `true`, если команда корректна и применена к `WorldState`.
pub fn apply_command(
    world: &mut WorldState,
    player_id: u32,
    cmd: GameCommand,
    balance: &BalanceConfig,
) -> bool {
    match cmd {
        GameCommand::SquadOrderPoint { x, y } => {
            if !x.is_finite() || !y.is_finite() {
                return false;
            }
            world
                .drones
                .order_squad_point(&mut world.bases, player_id, x, y, balance);
            true
        }
        GameCommand::SquadOrderEntity {
            target_player_id,
            slot,
        } => world
            .drones
            .order_squad_entity(&mut world.bases, player_id, target_player_id, slot, balance),
        GameCommand::SquadRecallHome => {
            world.drones.recall_squad_home(&mut world.bases, player_id);
            true
        }
        GameCommand::SquadSetAutoReinforce { enabled } => {
            let Some(base) = world.bases.get_mut(&player_id) else {
                return false;
            };
            base.squad.auto_reinforce = enabled;
            true
        }
        GameCommand::BaseMove { x, y } => {
            if !x.is_finite() || !y.is_finite() {
                return false;
            }
            let Some(base) = world.bases.get_mut(&player_id) else {
                return false;
            };
            movement::set_base_move(base, x, y, balance);
            true
        }
        GameCommand::BaseTeleport { x, y } => {
            if !x.is_finite() || !y.is_finite() {
                return false;
            }
            movement::start_teleport(
                &mut world.bases,
                &world.drones.items,
                player_id,
                x,
                y,
                balance,
            )
            .is_ok()
        }
        GameCommand::SetFocus {
            target_player_id,
            slot,
        } => combat::set_manual_focus(&mut world.bases, player_id, target_player_id, slot),
        GameCommand::ClearFocus => {
            let Some(base) = world.bases.get_mut(&player_id) else {
                return false;
            };
            base.combat.manual_focus = None;
            true
        }
        GameCommand::Build { slot, kind } => {
            let Some(base) = world.bases.get_mut(&player_id) else {
                return false;
            };
            building::build(&mut base.grid, &mut base.economy, slot, kind, balance).is_ok()
        }
        GameCommand::Upgrade { slot } => world.upgrade_module(player_id, slot, balance).is_ok(),
        GameCommand::Repair { slot } => {
            let Some(base) = world.bases.get_mut(&player_id) else {
                return false;
            };
            building::start_repair(&mut base.grid, &mut base.economy, slot, balance).is_ok()
        }
        GameCommand::Sell { slot } => world.sell_building(player_id, slot, balance).is_ok(),
        GameCommand::SetBarracksMode {
            slot,
            paused,
            drone_kind,
        } => {
            let Some(base) = world.bases.get_mut(&player_id) else {
                return false;
            };
            building::set_barracks_mode(&mut base.grid, slot, paused, drone_kind, balance).is_ok()
        }
        GameCommand::SetTurretMode { slot, mode } => {
            let Some(base) = world.bases.get_mut(&player_id) else {
                return false;
            };
            building::set_turret_mode(&mut base.grid, slot, mode, balance).is_ok()
        }
    }
}
