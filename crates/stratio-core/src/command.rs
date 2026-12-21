//! Единый слой игровых команд `GameCommand` и системных действий комнаты `RoomAction`.
//! Опирается на docs/architecture.md §8–§9: живые игроки (`stratio-game`) и PvP-боты (`ai/`)
//! проходят через одну и ту же функцию `apply_command`, включая серверную проверку
//! видимости цели (`Anti-MapHack`) и каскадный ретаргет при продаже.

use crate::building;
use crate::config::BalanceConfig;
use crate::movement;
use crate::orders;
use crate::targeting;
use crate::types::{
    ActionError, BuildingKind, DroneKind, OrderTarget, ParticipantKind, SlotId, TurretMode,
};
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
            let base = world.bases.get_mut(&player_id).ok_or(ActionError::InvalidSlot)?;
            if kind == BuildingKind::Node && base.motion.is_teleporting() {
                return Err(ActionError::InvalidSlot);
            }
            building::build(&mut base.grid, &mut base.economy, slot, kind, balance)
        }
        GameCommand::Upgrade { slot } => apply_upgrade(world, player_id, slot, balance),
        GameCommand::Repair { slot } => {
            let base = world.bases.get_mut(&player_id).ok_or(ActionError::InvalidSlot)?;
            building::start_repair(&mut base.grid, &mut base.economy, slot, balance)
        }
        GameCommand::Sell { slot } => apply_sell(world, player_id, slot, balance),
        GameCommand::SetBarracksMode { slot, drone_kind } => {
            let base = world.bases.get_mut(&player_id).ok_or(ActionError::InvalidSlot)?;
            building::set_barracks_mode(&mut base.grid, slot, drone_kind, balance)
        }
        GameCommand::SetTurretMode { slot, mode } => {
            let base = world.bases.get_mut(&player_id).ok_or(ActionError::InvalidSlot)?;
            building::set_turret_mode(&mut base.grid, slot, mode, balance)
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

/// Апгрейдит модуль; при апгрейде Ядра выдаёт щит `HqUpgrade`, не укорачивая более длинный спавн-щит.
fn apply_upgrade(
    world: &mut WorldState,
    player_id: u32,
    slot: SlotId,
    balance: &BalanceConfig,
) -> Result<(), ActionError> {
    let base = world
        .bases
        .get_mut(&player_id)
        .ok_or(ActionError::InvalidSlot)?;
    let is_hq = base
        .grid
        .buildings()
        .get(&slot)
        .is_some_and(|b| b.kind == BuildingKind::Hq);
    if is_hq && base.motion.is_teleporting() {
        return Err(ActionError::InvalidSlot);
    }

    building::upgrade(&mut base.grid, &mut base.economy, slot, balance)?;

    if is_hq {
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
        // При апгрейде Ядра база уходит в следующее кольцо — сбрасываем все старые цели базы и дронов.
        base.motion = BaseMotion::Idle;
        orders::recall_squad_home(&mut world.drones, &mut world.bases, player_id);
    }
    Ok(())
}

/// Продаёт здание с возвратом ресурсов и переводит фокус/приказы атакующих со всех снесённых слотов
/// (включая каскадно отвалившиеся модули!).
fn apply_sell(
    world: &mut WorldState,
    player_id: u32,
    slot: SlotId,
    balance: &BalanceConfig,
) -> Result<(), ActionError> {
    let (removed_slots, fallback_xy) = {
        let base = world
            .bases
            .get_mut(&player_id)
            .ok_or(ActionError::InvalidSlot)?;
        let removed = building::sell(&mut base.grid, &mut base.economy, slot, balance)?;
        let slots: Vec<SlotId> = removed.into_iter().map(|(s, _)| s).collect();
        (slots, (base.x, base.y))
    };

    let hex_size = balance.world.hex_size;
    for removed_slot in removed_slots {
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
    Ok(())
}
