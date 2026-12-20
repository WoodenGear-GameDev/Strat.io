//! Единый слой игровых команд `GameCommand` и системных действий комнаты `RoomAction`.
//! Опирается на docs/architecture.md §8–§9: живые игроки (`stratio-game`), PvP-боты и системный
//! Улей (`ai/`) проходят через одну и ту же функцию `apply_command`, включая серверную проверку
//! видимости цели (`Anti-MapHack`) и каскадный ретаргет при продаже.

use crate::arena;
use crate::building;
use crate::combat;
use crate::config::BalanceConfig;
use crate::drone;
use crate::movement;
use crate::pve;
use crate::targeting;
use crate::types::{
    ActionError, BuildingKind, DroneKind, ParticipantKind, SlotId, TargetSlot, TurretMode,
};
use crate::vision;
use crate::world::{BaseMotion, BaseShield, RoomAction, WorldState};

/// Единая игровая команда участника (игрока, бота или Улья), исполняемая в Фазе 1 тика.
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
    SquadOrderPoint {
        x: f32,
        y: f32,
    },
    SquadOrderEntity {
        target_player_id: u32,
        slot: SlotId,
    },
    SquadOrderAttractor {
        attractor_id: u32,
    },
    SquadOrderCrystal {
        crystal_id: u32,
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
        GameCommand::SquadOrderPoint { x, y } => {
            ensure_finite(x, y)?;
            if !world.bases.contains_key(&player_id) {
                return Err(ActionError::InvalidSlot);
            }
            drone::order_squad_point(&mut world.drones, &mut world.bases, player_id, x, y, balance);
            Ok(())
        }
        GameCommand::SquadOrderEntity {
            target_player_id,
            slot,
        } => {
            ensure_target_slot_visible(world, player_id, target_player_id, slot, balance)?;
            drone::order_squad_entity(
                &mut world.drones,
                &mut world.bases,
                player_id,
                target_player_id,
                slot,
                balance,
            )
            .then_some(())
            .ok_or(ActionError::InvalidSlot)
        }
        GameCommand::SquadOrderAttractor { attractor_id } => drone::order_squad_attractor(
            &mut world.drones,
            &mut world.bases,
            &world.attractors.items,
            player_id,
            attractor_id,
        )
        .then_some(())
        .ok_or(ActionError::InvalidSlot),
        GameCommand::SquadOrderCrystal { crystal_id } => {
            ensure_crystal_visible(world, player_id, crystal_id, balance)?;
            drone::order_squad_crystal(
                &mut world.drones,
                &mut world.bases,
                &world.crystals.items,
                player_id,
                crystal_id,
            )
            .then_some(())
            .ok_or(ActionError::InvalidSlot)
        }
        GameCommand::SquadRecallHome => {
            if !world.bases.contains_key(&player_id) {
                return Err(ActionError::InvalidSlot);
            }
            drone::recall_squad_home(&mut world.drones, &mut world.bases, player_id);
            Ok(())
        }
        GameCommand::SquadSetAutoReinforce { enabled } => {
            world.bases.get_mut(&player_id).ok_or(ActionError::InvalidSlot)?.squad.auto_reinforce =
                enabled;
            Ok(())
        }
        GameCommand::BaseMove { x, y } => {
            ensure_finite(x, y)?;
            let base = world.bases.get_mut(&player_id).ok_or(ActionError::InvalidSlot)?;
            movement::set_base_move(base, x, y, balance);
            Ok(())
        }
        GameCommand::BaseTeleport { x, y } => {
            ensure_finite(x, y)?;
            movement::start_teleport(&mut world.bases, &world.drones.items, player_id, x, y, balance)
        }
        GameCommand::SetFocus {
            target_player_id,
            slot,
        } => apply_set_focus(world, player_id, target_player_id, slot, balance),
        GameCommand::ClearFocus => {
            world.bases.get_mut(&player_id).ok_or(ActionError::InvalidSlot)?.combat.manual_focus =
                None;
            Ok(())
        }
    }
}

fn ensure_finite(x: f32, y: f32) -> Result<(), ActionError> {
    if x.is_finite() && y.is_finite() {
        Ok(())
    } else {
        Err(ActionError::InvalidSlot)
    }
}

/// Удаляет участника `player_id` из мира (его базу и всех его дронов)
/// и переводит/сбрасывает фокус и приказы всех, кто на него целился.
pub fn remove_player(world: &mut WorldState, player_id: u32) {
    world.bases.remove(&player_id);
    world.drones.remove_player_drones(player_id);
    combat::retarget_attackers(&mut world.bases, player_id, None, None, None);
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
        RoomAction::SpawnHive { slot_index } => {
            pve::spawn_hive(world, slot_index, balance);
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

    building::upgrade(&mut base.grid, &mut base.economy, slot, balance)?;

    if is_hq {
        let upgrade_sec = balance.world.hq_upgrade_shield_sec;
        // Если на базе ещё висит более длинный стартовый щит (например, 35 с > 5 с),
        // сохраняем его длительность, но переводим тип в `HqUpgrade` ради иммунитета к давлению колец.
        let remaining_sec = match base.combat.shield {
            BaseShield::Spawn { remaining_sec } | BaseShield::HqUpgrade { remaining_sec } => {
                remaining_sec.max(upgrade_sec)
            }
            BaseShield::None => upgrade_sec,
        };
        base.combat.shield = BaseShield::HqUpgrade { remaining_sec };
        // При апгрейде Ядра база уходит в следующее кольцо — сбрасываем все старые цели базы и дронов.
        if matches!(base.motion, BaseMotion::MoveTo { .. }) {
            base.motion = BaseMotion::Idle;
        }
        base.combat.manual_focus = None;
        drone::recall_squad_home(&mut world.drones, &mut world.bases, player_id);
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
        combat::retarget_attackers(
            &mut world.bases,
            player_id,
            Some(removed_slot),
            next_slot,
            Some(fallback_xy),
        );
    }
    Ok(())
}

/// Устанавливает ручной фокус-таргет турелей после проверки существования, отсутствия щита и видимости.
fn apply_set_focus(
    world: &mut WorldState,
    player_id: u32,
    target_player_id: u32,
    slot: SlotId,
    balance: &BalanceConfig,
) -> Result<(), ActionError> {
    if player_id == target_player_id {
        return Err(ActionError::InvalidSlot);
    }
    ensure_target_slot_visible(world, player_id, target_player_id, slot, balance)?;

    let target = world
        .bases
        .get(&target_player_id)
        .ok_or(ActionError::InvalidSlot)?;
    if target.combat.has_shield() || !target.grid.has_building(slot) {
        return Err(ActionError::InvalidSlot);
    }

    let base = world
        .bases
        .get_mut(&player_id)
        .ok_or(ActionError::InvalidSlot)?;
    base.combat.manual_focus = Some(TargetSlot {
        owner_id: target_player_id,
        slot,
    });
    Ok(())
}

/// Anti-MapHack проверка: цель в `SquadOrderEntity` / `SetFocus` обязана попадать в обзор
/// (плюс `server_fog_pad`), если атакующий не является системным Ульем.
fn ensure_target_slot_visible(
    world: &WorldState,
    player_id: u32,
    target_player_id: u32,
    slot: SlotId,
    balance: &BalanceConfig,
) -> Result<(), ActionError> {
    let attacker = world
        .bases
        .get(&player_id)
        .ok_or(ActionError::InvalidSlot)?;
    if attacker.is_hive() {
        return Ok(());
    }
    let target = world
        .bases
        .get(&target_player_id)
        .ok_or(ActionError::InvalidSlot)?;
    if !target.grid.has_building(slot) {
        return Err(ActionError::InvalidSlot);
    }

    let vision_areas = vision::collect_player_vision(
        attacker.id,
        attacker.x,
        attacker.y,
        &attacker.grid,
        &world.drones.items,
        balance,
    );
    let (wx, wy) = arena::slot_world_pos(target.x, target.y, slot, balance.world.hex_size);
    if !vision::is_point_visible(wx, wy, &vision_areas, balance.world.server_fog_pad) {
        return Err(ActionError::InvalidSlot);
    }
    Ok(())
}

/// Anti-MapHack проверка: кристалл в `SquadOrderCrystal` обязан попадать в обзор игрока.
fn ensure_crystal_visible(
    world: &WorldState,
    player_id: u32,
    crystal_id: u32,
    balance: &BalanceConfig,
) -> Result<(), ActionError> {
    let attacker = world
        .bases
        .get(&player_id)
        .ok_or(ActionError::InvalidSlot)?;
    if attacker.is_hive() {
        return Ok(());
    }
    let crystal = world
        .crystals
        .items
        .iter()
        .find(|c| c.id == crystal_id && c.hp > 0.0)
        .ok_or(ActionError::InvalidSlot)?;
    let vision_areas = vision::collect_player_vision(
        attacker.id,
        attacker.x,
        attacker.y,
        &attacker.grid,
        &world.drones.items,
        balance,
    );
    if !vision::is_circle_visible(
        crystal.x,
        crystal.y,
        crystal.radius + balance.world.server_fog_pad,
        &vision_areas,
    ) {
        return Err(ActionError::InvalidSlot);
    }
    Ok(())
}
