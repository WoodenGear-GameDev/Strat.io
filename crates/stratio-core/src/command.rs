//! Единый слой игровых команд `GameCommand` и системных действий комнаты `RoomAction`.
//! Опирается на docs/architecture.md §8–§9: живые игроки (`stratio-game`) и PvP-боты (`ai/`)
//! проходят через одну и ту же функцию `apply_command`, включая серверную проверку
//! видимости цели (`Anti-MapHack`) и каскадный ретаргет при продаже.

use crate::building::{self, BaseAction};
use crate::config::BalanceConfig;
use crate::movement;
use crate::orders;
use crate::targeting;
use crate::types::{ActionError, ParticipantKind};
use stratio_types::{BuildingKind, DroneKind, OrderTarget, SlotId, TurretMode};
use crate::world::{BaseMotion, BaseShield, RoomAction, WorldState};

/// Единая игровая команда участника (игрока или PvP-бота), исполняемая в Фазе 1 тика.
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
        drone_kind: DroneKind,
    },
    SetTurretMode {
        slot: SlotId,
        mode: TurretMode,
    },
    SquadOrder(OrderTarget),
    SquadRecallHome,
    SquadSetAutoReinforce {
        enabled: bool,
    },
    BaseOrder(Option<OrderTarget>),
    BaseTeleport {
        x: f32,
        y: f32,
    },
    SetTeleportAim {
        active: bool,
    },
}

/// Исполняет одну команду `GameCommand` от имени участника `player_id`.
/// Возвращает `Ok(())` при успешном применении или конкретную причину отказа `ActionError`.
pub fn apply_command(
    world: &mut WorldState,
    player_id: u32,
    cmd: GameCommand,
    balance: &BalanceConfig,
) -> Result<(), ActionError> {
    match cmd {
        GameCommand::Build { slot, kind } => {
            apply_base_cmd(world, player_id, BaseAction::Build(slot, kind), balance)
        }
        GameCommand::Upgrade { slot } => {
            apply_base_cmd(world, player_id, BaseAction::Upgrade(slot), balance)
        }
        GameCommand::Repair { slot } => {
            apply_base_cmd(world, player_id, BaseAction::Repair(slot), balance)
        }
        GameCommand::Sell { slot } => {
            apply_base_cmd(world, player_id, BaseAction::Sell(slot), balance)
        }
        GameCommand::SetBarracksMode { slot, drone_kind } => {
            apply_base_cmd(world, player_id, BaseAction::SetBarracksMode(slot, drone_kind), balance)
        }
        GameCommand::SetTurretMode { slot, mode } => {
            apply_base_cmd(world, player_id, BaseAction::SetTurretMode(slot, mode), balance)
        }
        GameCommand::SquadOrder(target) => orders::issue_squad_order(world, player_id, target, balance),
        GameCommand::SquadRecallHome => {
            if !world.bases.contains_key(&player_id) {
                return Err(ActionError::InvalidSlot);
            }
            orders::recall_squad_home(&mut world.drones, &mut world.bases, player_id);
            Ok(())
        }
        GameCommand::SquadSetAutoReinforce { enabled } => {
            world.bases.get_mut(&player_id).ok_or(ActionError::InvalidSlot)?.squad.auto_reinforce =
                enabled;
            Ok(())
        }
        GameCommand::BaseOrder(order) => orders::issue_base_order(world, player_id, order, balance),
        GameCommand::BaseTeleport { x, y } => {
            if !x.is_finite() || !y.is_finite() {
                return Err(ActionError::InvalidSlot);
            }
            movement::start_teleport(&mut world.bases, &world.drones.items, player_id, x, y, balance)
        }
        GameCommand::SetTeleportAim { active } => {
            world.bases.get_mut(&player_id).ok_or(ActionError::InvalidSlot)?.teleport_aiming =
                active;
            Ok(())
        }
    }
}

/// Удаляет участника `player_id` из мира (его базу и всех его дронов)
/// и переводит/сбрасывает фокус и приказы всех, кто на него целился.
pub fn remove_player(world: &mut WorldState, player_id: u32) {
    world.bases.remove(&player_id);
    world.drones.remove_player_drones(player_id);
    orders::retarget_building_attackers(&mut world.bases, player_id, None, None, None);
}

/// Исполняет системное действие директора комнаты (`RoomAction`) в Фазе 1 тика.
pub fn apply_room_action(world: &mut WorldState, action: RoomAction, balance: &BalanceConfig) {
    match action {
        RoomAction::SpawnBot { nickname } => {
            let _ = world.spawn_base(nickname, ParticipantKind::Bot, balance);
        }
        RoomAction::DespawnBot { player_id } => {
            if world.bases.get(&player_id).is_some_and(|b| b.is_bot()) {
                remove_player(world, player_id);
            }
        }
    }
}

/// Применяет действие над модулями базы через единый `building::apply_base_action`
/// и исполняет серверные побочные эффекты (`HqUpgrade`-щит/отзыв отряда и ретаргет после `Sell`).
fn apply_base_cmd(
    world: &mut WorldState,
    player_id: u32,
    action: BaseAction,
    balance: &BalanceConfig,
) -> Result<(), ActionError> {
    let (outcome, fallback_xy) = {
        let base = world.bases.get_mut(&player_id).ok_or(ActionError::InvalidSlot)?;
        let is_teleporting = base.motion.is_teleporting();
        let outcome = building::apply_base_action(
            &mut base.grid,
            &mut base.economy,
            is_teleporting,
            action,
            balance,
        )?;
        if outcome.upgraded_hq {
            let upgrade_sec = balance.world.hq_upgrade_shield_sec;
            // Если на базе ещё висит более длинный стартовый щит (например, `18` с > `15` с),
            // сохраняем его длительность, но переводим тип в `HqUpgrade` ради иммунитета к давлению колец.
            let remaining_sec = match base.combat.shield {
                BaseShield::Spawn { remaining_sec } | BaseShield::HqUpgrade { remaining_sec } => {
                    remaining_sec.max(upgrade_sec)
                }
                BaseShield::None => upgrade_sec,
            };
            base.combat.shield = BaseShield::HqUpgrade { remaining_sec };
            base.motion = BaseMotion::Idle;
        }
        (outcome, (base.x, base.y))
    };

    if outcome.upgraded_hq {
        orders::recall_squad_home(&mut world.drones, &mut world.bases, player_id);
    }

    if !outcome.removed_slots.is_empty() {
        let hex_size = balance.world.hex_size;
        for (removed_slot, _) in outcome.removed_slots {
            let next_slot = world
                .bases
                .get(&player_id)
                .and_then(|b| targeting::find_next_focus_toward_hq(b, removed_slot, hex_size));
            orders::retarget_building_attackers(
                &mut world.bases,
                player_id,
                Some(removed_slot),
                next_slot,
                Some(fallback_xy),
            );
        }
    }
    Ok(())
}
