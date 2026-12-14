//! Боевые данные игрока (`BaseShield`, `PlayerCombat`) и событийные буферы комнаты (`CombatState`).
//! Опирается на docs/architecture.md §6–§9.

use std::collections::BTreeMap;

use crate::building::SlotId;
use crate::world::PlayerBase;

use super::destroy::{GameOverEvent, RedFogSpot};
use super::hitscan::HitscanShotEvent;
use super::melee::MeleeHitEvent;
use super::targeting::TargetSlot;

/// Конечный автомат щита базы (исключает «вечный» иммунитет к давлению колец после истечения щита).
#[derive(Clone, Copy, PartialEq)]
pub enum BaseShield {
    None,
    /// Спавн-щит (`40` с при входе в комнату).
    Spawn { remaining_sec: f32 },
    /// Щит апа Ядра (`15` с) — на время действия также отключает давление колец для своих дронов.
    HqUpgrade { remaining_sec: f32 },
}

impl BaseShield {
    pub fn is_active(self) -> bool {
        !matches!(self, Self::None)
    }

    pub fn is_ring_pressure_immune(self) -> bool {
        matches!(self, Self::HqUpgrade { .. })
    }

    pub fn tick(&mut self, dt_sec: f32) {
        if let Self::Spawn { remaining_sec } | Self::HqUpgrade { remaining_sec } = self {
            *remaining_sec -= dt_sec;
            if *remaining_sec <= 0.0 {
                *self = Self::None;
            }
        }
    }

    pub fn snapshot_info(self) -> Option<(f32, bool)> {
        match self {
            Self::None => None,
            Self::Spawn { remaining_sec } => Some((remaining_sec, false)),
            Self::HqUpgrade { remaining_sec } => Some((remaining_sec, true)),
        }
    }
}

/// Боевые данные уровня одного игрока (хранятся прямо в `PlayerBase`).
pub struct PlayerCombat {
    pub shield: BaseShield,
    pub manual_focus: Option<TargetSlot>,
    pub last_attacked_sec: f32,
    pub hq_damage_by_player: BTreeMap<u32, f32>,
}

impl PlayerCombat {
    pub fn new(spawn_protection_sec: f32) -> Self {
        Self {
            shield: BaseShield::Spawn {
                remaining_sec: spawn_protection_sec,
            },
            manual_focus: None,
            last_attacked_sec: 999.0,
            hq_damage_by_player: BTreeMap::new(),
        }
    }

    pub fn has_shield(&self) -> bool {
        self.shield.is_active()
    }
}

/// Боевые буферы уровня всей комнаты (`WorldState.combat`).
pub struct CombatState {
    pub red_fog: Vec<RedFogSpot>,
    pub last_hitscan_shots: Vec<HitscanShotEvent>,
    pub last_melee_hits: Vec<MeleeHitEvent>,
    pub last_game_overs: Vec<GameOverEvent>,
}

impl CombatState {
    pub fn new() -> Self {
        Self {
            red_fog: Vec::new(),
            last_hitscan_shots: Vec::new(),
            last_melee_hits: Vec::new(),
            last_game_overs: Vec::new(),
        }
    }

    /// Очищает одноразовые событийные буферы в начале нового тика.
    pub fn begin_tick(&mut self) {
        self.last_hitscan_shots.clear();
        self.last_melee_hits.clear();
        self.last_game_overs.clear();
    }

    pub fn take_game_overs(&mut self) -> Vec<GameOverEvent> {
        std::mem::take(&mut self.last_game_overs)
    }
}

/// Задаёт ручной фокус огня турелям и гарнизону (`SetFocus`).
/// Возвращает `true`, если цель существует и фокус записан.
pub fn set_manual_focus(
    bases: &mut BTreeMap<u32, PlayerBase>,
    player_id: u32,
    target_player_id: u32,
    slot: SlotId,
) -> bool {
    if player_id == target_player_id {
        return false;
    }
    let valid = bases
        .get(&target_player_id)
        .is_some_and(|tb| tb.grid.has_building(slot));
    if !valid {
        return false;
    }
    let Some(base) = bases.get_mut(&player_id) else {
        return false;
    };
    base.combat.manual_focus = Some(TargetSlot {
        owner_id: target_player_id,
        slot,
    });
    true
}
