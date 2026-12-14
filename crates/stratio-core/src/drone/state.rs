//! Состояние отряда игрока (`SquadState`) и хранилище дронов комнаты (`DronesState`).
//! Опирается на docs/architecture.md §5, §6 и §8.

use std::collections::BTreeMap;

use crate::building::SlotId;
use crate::combat;
use crate::config::BalanceConfig;
use crate::world::PlayerBase;

use super::model::{Drone, DroneState, SquadOrder, SquadTarget};
use super::{spawner, steering};

/// Данные отряда уровня одного игрока (хранятся прямо в `PlayerBase`).
#[derive(Clone, Copy)]
pub struct SquadState {
    pub order: SquadOrder,
    pub auto_reinforce: bool,
}

impl SquadState {
    pub fn new() -> Self {
        Self {
            order: SquadOrder::None,
            auto_reinforce: false,
        }
    }
}

/// Состояние подсистемы дронов уровня всей комнаты.
pub struct DronesState {
    pub items: Vec<Drone>,
    next_id: u32,
}

impl DronesState {
    pub fn new() -> Self {
        Self {
            items: Vec::new(),
            next_id: 1,
        }
    }

    pub fn remove_player_drones(&mut self, player_id: u32) {
        self.items.retain(|d| d.owner_id != player_id);
    }

    /// Задаёт точку цели отряда игрока и переводит всех его дронов в `DroneState::SquadTransit`.
    pub fn order_squad_point(
        &mut self,
        bases: &mut BTreeMap<u32, PlayerBase>,
        player_id: u32,
        x: f32,
        y: f32,
        balance: &BalanceConfig,
    ) {
        let Some(base) = bases.get(&player_id) else {
            return;
        };
        let r_dock = steering::dock_radius(base.grid.welzl().radius, balance);
        if (x - base.x).hypot(y - base.y) <= r_dock {
            self.recall_squad_home(bases, player_id);
            return;
        }
        self.assign_squad_target(bases, player_id, SquadTarget::Point { x, y });
    }

    /// Задаёт целью отряда конкретный вражеский модуль `(target_player_id, slot)`.
    pub fn order_squad_entity(
        &mut self,
        bases: &mut BTreeMap<u32, PlayerBase>,
        player_id: u32,
        target_player_id: u32,
        slot: SlotId,
        balance: &BalanceConfig,
    ) -> bool {
        if player_id == target_player_id || !bases.contains_key(&player_id) {
            return false;
        }
        let Some(tb) = bases.get(&target_player_id) else {
            return false;
        };
        if !tb.grid.has_building(slot) {
            return false;
        }
        let (tx, ty) = combat::building_world_pos(tb, slot, balance.world.hex_size);
        self.assign_squad_target(
            bases,
            player_id,
            SquadTarget::Entity {
                target_player_id,
                slot,
                last_x: tx,
                last_y: ty,
            },
        );
        true
    }

    /// Отзывает всех дронов игрока обратно в гарнизон и сбрасывает приказ отряда.
    pub fn recall_squad_home(&mut self, bases: &mut BTreeMap<u32, PlayerBase>, player_id: u32) {
        if let Some(base) = bases.get_mut(&player_id) {
            base.squad.order = SquadOrder::None;
        }
        for d in &mut self.items {
            if d.owner_id == player_id {
                d.state = DroneState::Garrison;
            }
        }
    }

    /// Тикает спавн дронов из Казарм одной базы `base`.
    pub fn step_barracks_for_base(
        &mut self,
        base: &mut PlayerBase,
        dt_sec: f32,
        balance: &BalanceConfig,
    ) {
        spawner::step_barracks_spawns(
            base.id,
            base.x,
            base.y,
            &mut base.grid,
            &mut base.economy,
            base.squad.auto_reinforce,
            base.squad.order,
            &mut self.items,
            &mut self.next_id,
            dt_sec,
            balance,
        );
    }

    /// Продвигает всех дронов комнаты на шаг `dt_sec`.
    pub fn step_drones(
        &mut self,
        bases: &BTreeMap<u32, PlayerBase>,
        dt_sec: f32,
        balance: &BalanceConfig,
    ) {
        steering::step_drones(&mut self.items, bases, dt_sec, balance);
    }

    /// Автосброс пустого отряда в конце тика (если все дроны отряда погибли и автоподкрепление выкл.).
    pub fn clear_empty_squad_orders(&self, bases: &mut BTreeMap<u32, PlayerBase>) {
        for base in bases.values_mut() {
            let has_squad = self
                .items
                .iter()
                .any(|d| d.owner_id == base.id && d.state.is_squad());
            if let SquadOrder::Active { had_drones, .. } = &mut base.squad.order {
                if has_squad {
                    *had_drones = true;
                } else if !base.squad.auto_reinforce && *had_drones {
                    base.squad.order = SquadOrder::None;
                }
            }
        }
    }

    fn assign_squad_target(
        &mut self,
        bases: &mut BTreeMap<u32, PlayerBase>,
        player_id: u32,
        target: SquadTarget,
    ) {
        let mut had_drones = false;
        for d in &mut self.items {
            if d.owner_id == player_id {
                d.state = DroneState::SquadTransit;
                had_drones = true;
            }
        }
        if let Some(base) = bases.get_mut(&player_id) {
            base.squad.order = SquadOrder::Active { target, had_drones };
        }
    }
}
