//! Единый контракт игровых команд `GameCommand` для ИИ и системного Улья.
//! Опирается на docs/architecture.md §9: Улей и боты действуют строго через те же правила
//! `building::*` и `WorldState::*`, что и живые игроки.

use crate::building::{self, BuildingKind, SlotId, TurretMode};
use crate::config::BalanceConfig;
use crate::drone::DroneKind;

use super::state::WorldState;

/// Игровая команда участника (Улья или бота), исполняемая в Фазе 1 тика.
/// Варианты для PvP-ботов (`Sell`, `SetTurretMode`, `BaseMove`, `BaseTeleport`, `SquadSetAutoReinforce`)
/// добавляются Just-In-Time на шаге C.3d.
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
            world.order_squad_point(player_id, x, y, balance);
            true
        }
        GameCommand::SquadOrderEntity {
            target_player_id,
            slot,
        } => {
            world.order_squad_entity(player_id, target_player_id, slot, balance);
            true
        }
        GameCommand::SquadRecallHome => {
            world.recall_squad_home(player_id);
            true
        }
        GameCommand::SquadSetAutoReinforce { enabled } => {
            world.set_auto_reinforce(player_id, enabled);
            true
        }
        GameCommand::BaseMove { x, y } => {
            if !x.is_finite() || !y.is_finite() {
                return false;
            }
            world.set_base_move(player_id, x, y, balance);
            true
        }
        GameCommand::BaseTeleport { x, y } => {
            if !x.is_finite() || !y.is_finite() {
                return false;
            }
            world.start_teleport(player_id, x, y, balance).is_ok()
        }
        GameCommand::SetFocus {
            target_player_id,
            slot,
        } => {
            world.set_manual_focus(player_id, target_player_id, slot);
            true
        }
        GameCommand::ClearFocus => {
            if let Some(base) = world.base_mut(player_id) {
                base.manual_focus = None;
                true
            } else {
                false
            }
        }
        GameCommand::Build { slot, kind } => {
            let Some(base) = world.base_mut(player_id) else {
                return false;
            };
            building::build(&mut base.grid, &mut base.economy, slot, kind, balance).is_ok()
        }
        GameCommand::Upgrade { slot } => {
            let Some(base) = world.base_mut(player_id) else {
                return false;
            };
            let is_hq = base
                .grid
                .buildings()
                .get(&slot)
                .is_some_and(|b| b.kind == BuildingKind::Hq);
            if building::upgrade(&mut base.grid, &mut base.economy, slot, balance).is_ok() {
                if is_hq {
                    base.on_hq_upgraded(balance);
                }
                true
            } else {
                false
            }
        }
        GameCommand::Repair { slot } => {
            let Some(base) = world.base_mut(player_id) else {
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
            let Some(base) = world.base_mut(player_id) else {
                return false;
            };
            building::set_barracks_mode(&mut base.grid, slot, paused, drone_kind, balance).is_ok()
        }
        GameCommand::SetTurretMode { slot, mode } => {
            let Some(base) = world.base_mut(player_id) else {
                return false;
            };
            building::set_turret_mode(&mut base.grid, slot, mode, balance).is_ok()
        }
    }
}
