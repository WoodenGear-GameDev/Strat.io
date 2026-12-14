//! Хранилище и цикл спавна разрушаемых PvE-Аттракторов (`AttractorState`).
//! Опирается на docs/architecture.md §9: до 2 активных Аттракторов, 20-секундный телеграф
//! и спавн по таймеру `spawn_interval_sec`.

use std::collections::BTreeMap;

use crate::config::BalanceConfig;
use crate::world::{self, PlayerBase};

use super::model::{self, Attractor};

/// Доменная соль потока Аттракторов (отделяет их от спавна баз при одинаковых `(tick, id)`).
const ATTRACTOR_SALT: u64 = 0x1319_8A2E_0370_7344;
/// Вторичная соль для генерации позиции Аттрактора независимо от выбора кольца.
const ATTRACTOR_POS_SALT: u64 = 0xA409_3822_299F_31D0;

/// Состояние подсистемы Аттракторов одной комнаты.
pub struct AttractorState {
    pub items: Vec<Attractor>,
    next_id: u32,
    spawn_timer_sec: f32,
    world_seed: u64,
}

impl AttractorState {
    pub fn new(balance: &BalanceConfig, world_seed: u64) -> Self {
        Self {
            items: Vec::new(),
            next_id: 1,
            spawn_timer_sec: balance.pve.attractor.initial_delay_sec,
            world_seed,
        }
    }

    /// Спавнит новый Аттрактор в кольце `ring` (`0..=2`) в точке `(x, y)`, если не достигнут лимит.
    pub fn spawn(&mut self, ring: u8, x: f32, y: f32, balance: &BalanceConfig) {
        if self.items.len() >= balance.pve.attractor.max_active {
            return;
        }
        let id = self.next_id;
        self.next_id += 1;
        self.items.push(Attractor::new(id, ring, x, y, balance));
    }

    /// Тикает телеграфы существующих Аттракторов и запускает спавн нового, когда слот свободен.
    pub fn step(
        &mut self,
        tick: u32,
        bases: &BTreeMap<u32, PlayerBase>,
        dt_sec: f32,
        balance: &BalanceConfig,
    ) {
        for attr in &mut self.items {
            attr.step_telegraph(dt_sec);
        }

        if self.items.len() >= balance.pve.attractor.max_active {
            return;
        }

        self.spawn_timer_sec -= dt_sec;
        if self.spawn_timer_sec > 0.0 {
            return;
        }

        let mut players_in_ring = [0usize; 3];
        let mut occupied: Vec<(f32, f32)> = Vec::with_capacity(bases.len() + self.items.len());
        for base in bases.values() {
            let r = base.x.hypot(base.y);
            let ring_idx = if r <= balance.world.ring1_radius {
                0
            } else if r <= balance.world.ring2_radius {
                1
            } else {
                2
            };
            players_in_ring[ring_idx] += 1;
            occupied.push((base.x, base.y));
        }

        let mut has_attractor = [false; 3];
        for attr in &self.items {
            has_attractor[(attr.ring.min(2)) as usize] = true;
            occupied.push((attr.x, attr.y));
        }

        // Упаковываем 32-битные `tick` и `next_id` в разные половины `u64` без перекрытия бит.
        let event_key = ((tick as u64) << 32) | (self.next_id as u64);
        let ring_seed = world::mix_seed(self.world_seed ^ ATTRACTOR_SALT ^ event_key);
        let pos_seed = world::mix_seed(ring_seed ^ ATTRACTOR_POS_SALT);
        let ring = model::pick_spawn_ring(players_in_ring, has_attractor, ring_seed);
        let (x, y) = model::pick_spawn_position(ring, &occupied, balance, pos_seed);

        self.spawn(ring, x, y, balance);
        self.spawn_timer_sec = balance.pve.attractor.spawn_interval_sec;
    }
}
