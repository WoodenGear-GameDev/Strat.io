mod combat;
mod movement;
mod squads;
mod targeting;

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use crate::spatial::SpatialGrid;
use crate::types::{EntityId, PlayerId, PlayerState};

use super::{BuildingSnap, UnitSnap};

#[inline]
pub(super) fn formation_offset(slot: u16) -> (f32, f32) {
    static TABLE: OnceLock<[(f32, f32); 64]> = OnceLock::new();
    let tbl = TABLE.get_or_init(|| {
        std::array::from_fn(|s| {
            if s == 0 {
                (0.0, 0.0)
            } else {
                let angle = (s as f32) * 2.399963_f32;
                let r = 28.0 * (s as f32).sqrt();
                (angle.cos() * r, angle.sin() * r)
            }
        })
    });
    let idx = usize::from(slot);
    if idx < tbl.len() {
        tbl[idx]
    } else {
        let angle = (slot as f32) * 2.399963_f32;
        let r = 28.0 * (slot as f32).sqrt();
        (angle.cos() * r, angle.sin() * r)
    }
}

#[derive(Clone, Copy)]
pub(super) struct PatrolZone {
    pub cx: f32,
    pub cy: f32,
    pub inner_r: f32,
    pub def_r: f32,
}

pub(super) struct UnitStepCtx<'a> {
    pub aggro_r: f32,
    pub ring1_r2: f32,
    pub players: &'a HashMap<PlayerId, PlayerState>,
    pub grid: &'a SpatialGrid,
    pub b_grid: &'a SpatialGrid,
    pub unit_snapshot: &'a [UnitSnap],
    pub building_snapshot: &'a [BuildingSnap],
    pub base_patrol_circles: &'a HashMap<PlayerId, (f32, f32, f32)>,
    pub unit_hostile_to: &'a [PlayerId],
    pub building_shooting_owner: &'a [PlayerId],
    pub hostile_turret_senders: &'a HashSet<(PlayerId, PlayerId)>,
}

impl UnitStepCtx<'_> {
    #[inline]
    pub fn is_protected(&self, pid: PlayerId) -> bool {
        self.players
            .get(&pid)
            .is_some_and(|p| p.spawn_protection_left > 0.0)
    }

    #[inline]
    pub fn is_protected_for(&self, attacker: PlayerId, target: PlayerId) -> bool {
        if self.players.get(&attacker).is_some_and(|p| p.is_hive) {
            return false;
        }
        self.is_protected(target)
    }

    #[inline]
    pub fn is_patrol_unit_threat(
        &self,
        other_i: usize,
        def_pid: PlayerId,
        ox: f32,
        oy: f32,
        pz: PatrolZone,
    ) -> bool {
        let dx = ox - pz.cx;
        let dy = oy - pz.cy;
        let d2 = dx * dx + dy * dy;
        if d2 <= pz.inner_r * pz.inner_r {
            return true;
        }
        d2 <= pz.def_r * pz.def_r
            && self.unit_hostile_to.get(other_i).copied().unwrap_or(0) == def_pid
    }

    #[inline]
    pub fn is_patrol_turret_threat(
        &self,
        bi: usize,
        def_pid: PlayerId,
        bx: f32,
        by: f32,
        br: f32,
        pz: PatrolZone,
    ) -> bool {
        let lim = pz.def_r + br;
        let dx = bx - pz.cx;
        let dy = by - pz.cy;
        dx * dx + dy * dy <= lim * lim
            && self.building_shooting_owner.get(bi).copied().unwrap_or(0) == def_pid
    }

    #[inline]
    pub fn is_patrol_cached_building_valid(
        &self,
        bi: usize,
        def_pid: PlayerId,
        b_owner: PlayerId,
        bx: f32,
        by: f32,
        br: f32,
        pz: PatrolZone,
    ) -> bool {
        let lim = pz.def_r + br;
        let dx = bx - pz.cx;
        let dy = by - pz.cy;
        dx * dx + dy * dy <= lim * lim
            && (self.building_shooting_owner.get(bi).copied().unwrap_or(0) == def_pid
                || self.hostile_turret_senders.contains(&(def_pid, b_owner)))
    }
}

pub(super) struct UnitTarget {
    pub unit: Option<(EntityId, usize, f32, f32)>,
    pub building: Option<(EntityId, usize, PlayerId, f32, f32, f32, u8)>,
    pub bypass: Option<(f32, f32)>,
    pub hold_course: bool,
}
