//! 60 FPS визуальное сглаживание и анимационное состояние в Rust (`stratio-wasm`):
//! единая линейная интерполяция + мягкая экстраполяция `SmoothedPos` для баз и дронов,
//! курс дрона, доворот стволов Турелей и тряска/вспышка зданий при уроне.
//! Живёт строго в Rust, чтобы в TypeScript не было никакой расчётной/анимационной логики.

use std::collections::{HashMap, HashSet};
use std::f32::consts::{FRAC_PI_2, PI, TAU};

use stratio_core::building::BaseGrid;
use stratio_core::grid;
use stratio_core::types::{BuildingKind, SlotId};
use stratio_protocol::{BaseSnapshot, CrystalSnapshot, DroneSnapshot, HitscanShot};

use crate::net;

/// Длительность одного серверного тика (`20` Гц).
const SERVER_TICK_SEC: f32 = 0.05;
/// Минимальное и максимальное окно линейного перехода до новой точки снапшота (с).
const MIN_INTERP_SEC: f32 = 0.05;
const MAX_INTERP_SEC: f32 = 0.25;
/// Потолок мягкой затухающей экстраполяции по скорости при TCP-джиттере (с).
const MAX_EXTRAPOLATION_SEC: f32 = 0.20;
/// Порог мгновенного снапа (спавн или Гиперпрыжок, чтобы база не «летела» через всю карту).
const SMOOTH_SNAP_DIST: f32 = 220.0;
/// Минимальное смещение дрона за кадр для обновления его угла курса (px).
const HEADING_MIN_STEP: f32 = 0.20;
/// Скорость плавного доворота курса дрона и ствола Турели (рад/с).
const HEADING_TURN_SPEED: f32 = 16.0;
const TURRET_TURN_SPEED: f32 = 14.0;
/// Длительность тряски и вспышки здания при получении урона (с).
const BUILDING_HIT_SEC: f32 = 0.22;
/// Амплитуда тряски здания при попадании (px).
const BUILDING_SHAKE_PX: f32 = 3.5;

/// Срез состояния мира для синхронизации `VisualSmoother` после снапшота.
pub struct SyncInput<'a> {
    pub server_tick: u32,
    pub my_id: Option<u32>,
    pub my_origin: (f32, f32),
    pub my_base: &'a BaseGrid,
    pub other_bases: &'a [BaseSnapshot],
    pub drones: &'a [DroneSnapshot],
    pub crystals: &'a [CrystalSnapshot],
    pub shots: &'a [HitscanShot],
    pub hex_size: f32,
}

/// Уникальный ключ здания для трекинга угла Турели и вспышки урона: `(player_id, q, r, rhombus)`.
pub type BuildingKey = (u32, i32, i32, i8);

/// Единая 60 FPS линейная интерполяция + мягкая экстраполяция позиции (и для баз, и для дронов).
#[derive(Clone, Copy)]
struct SmoothedPos {
    prev: (f32, f32),
    target: (f32, f32),
    cur: (f32, f32),
    vel: (f32, f32),
    elapsed: f32,
    duration: f32,
}

impl SmoothedPos {
    fn new(pos: (f32, f32)) -> Self {
        Self {
            prev: pos,
            target: pos,
            cur: pos,
            vel: (0.0, 0.0),
            elapsed: 0.0,
            duration: MIN_INTERP_SEC,
        }
    }

    /// Задаёт новую серверную точку и вычисляет честную скорость по реальному числу тиков `step_sec`.
    fn set_target(&mut self, new_target: (f32, f32), step_sec: f32) {
        if (new_target.0 - self.cur.0).hypot(new_target.1 - self.cur.1) > SMOOTH_SNAP_DIST {
            *self = Self::new(new_target);
            return;
        }
        let safe_dt = step_sec.max(SERVER_TICK_SEC);
        self.vel = (
            (new_target.0 - self.target.0) / safe_dt,
            (new_target.1 - self.target.1) / safe_dt,
        );
        self.prev = self.cur;
        self.target = new_target;
        self.elapsed = 0.0;
        self.duration = step_sec.clamp(MIN_INTERP_SEC, MAX_INTERP_SEC);
    }

    /// Продвигает позицию на `dt_sec` и возвращает смещение `(dx, dy)` за этот кадр.
    fn step(&mut self, dt_sec: f32) -> (f32, f32) {
        let old = self.cur;
        self.elapsed += dt_sec;
        if self.elapsed <= self.duration {
            let t = (self.elapsed / self.duration).clamp(0.0, 1.0);
            self.cur = (
                self.prev.0 + (self.target.0 - self.prev.0) * t,
                self.prev.1 + (self.target.1 - self.prev.1) * t,
            );
        } else {
            // При задержке снапшота — короткая экстраполяция с линейно затухающей к нулю скоростью.
            let extra = (self.elapsed - self.duration).min(MAX_EXTRAPOLATION_SEC);
            let eff = extra - 0.5 * extra * extra / MAX_EXTRAPOLATION_SEC;
            self.cur = (
                self.target.0 + self.vel.0 * eff,
                self.target.1 + self.vel.1 * eff,
            );
        }
        (self.cur.0 - old.0, self.cur.1 - old.1)
    }
}

#[derive(Clone, Copy)]
struct SmoothedDrone {
    pos: SmoothedPos,
    heading: f32,
}

#[derive(Clone, Copy)]
struct TurretAngle {
    current: f32,
    target: f32,
}

#[derive(Clone, Copy)]
struct BuildingHitState {
    last_hp: f32,
    flash_sec: f32,
    phase: f32,
}

/// Хранит всё 60 FPS визуальное состояние клиента.
#[derive(Default)]
pub struct VisualSmoother {
    pub anim_time: f32,
    last_tick: Option<u32>,
    bases: HashMap<u32, SmoothedPos>,
    drones: HashMap<u32, SmoothedDrone>,
    crystals: HashMap<u32, SmoothedPos>,
    turrets: HashMap<BuildingKey, TurretAngle>,
    hits: HashMap<BuildingKey, BuildingHitState>,
}

impl VisualSmoother {
    pub fn clear(&mut self) {
        self.anim_time = 0.0;
        self.last_tick = None;
        self.bases.clear();
        self.drones.clear();
        self.crystals.clear();
        self.turrets.clear();
        self.hits.clear();
    }

    pub fn base_pos(&self, player_id: u32, fallback: (f32, f32)) -> (f32, f32) {
        self.bases.get(&player_id).map_or(fallback, |b| b.cur)
    }

    pub fn crystal_pos(&self, crystal_id: u32, fallback: (f32, f32)) -> (f32, f32) {
        self.crystals.get(&crystal_id).map_or(fallback, |c| c.cur)
    }

    pub fn drone_state(&self, drone_id: u32, fallback: (f32, f32)) -> (f32, f32, f32) {
        self.drones
            .get(&drone_id)
            .map_or((fallback.0, fallback.1, -FRAC_PI_2), |d| (d.pos.cur.0, d.pos.cur.1, d.heading))
    }

    pub fn turret_angle(&self, key: BuildingKey) -> f32 {
        self.turrets.get(&key).map_or(-FRAC_PI_2, |t| t.current)
    }

    /// Возвращает `(hit_flash 0..1, shake_x, shake_y)` для здания `key`.
    pub fn building_hit(&self, key: BuildingKey) -> (f32, f32, f32) {
        let Some(state) = self.hits.get(&key) else {
            return (0.0, 0.0, 0.0);
        };
        if state.flash_sec <= 0.0 {
            return (0.0, 0.0, 0.0);
        }
        let ratio = (state.flash_sec / BUILDING_HIT_SEC).clamp(0.0, 1.0);
        let amp = BUILDING_SHAKE_PX * ratio;
        let angle = self.anim_time * 55.0 + state.phase;
        (ratio, angle.cos() * amp, (angle * 1.37).sin() * amp)
    }

    /// Синхронизирует живые ID баз/дронов, цели интерполяции, урон по зданиям и поворот Турелей.
    pub fn sync(&mut self, input: SyncInput<'_>) {
        let step_sec = match self.last_tick {
            Some(prev) if input.server_tick > prev => (input.server_tick - prev) as f32 * SERVER_TICK_SEC,
            _ => SERVER_TICK_SEC,
        };
        self.last_tick = Some(input.server_tick);

        let mut live_bases = HashSet::with_capacity(input.other_bases.len() + 1);
        if let Some(id) = input.my_id {
            live_bases.insert(id);
            update_base(&mut self.bases, id, input.my_origin, step_sec);
        }
        for other in input.other_bases {
            live_bases.insert(other.player_id);
            update_base(&mut self.bases, other.player_id, (other.x, other.y), step_sec);
        }
        self.bases.retain(|id, _| live_bases.contains(id));

        let mut live_drones = HashSet::with_capacity(input.drones.len());
        for d in input.drones {
            live_drones.insert(d.id);
            match self.drones.get_mut(&d.id) {
                Some(entry) => entry.pos.set_target((d.x, d.y), step_sec),
                None => {
                    self.drones.insert(
                        d.id,
                        SmoothedDrone { pos: SmoothedPos::new((d.x, d.y)), heading: -FRAC_PI_2 },
                    );
                }
            }
        }
        self.drones.retain(|id, _| live_drones.contains(id));

        let mut live_crystals = HashSet::with_capacity(input.crystals.len());
        for c in input.crystals {
            live_crystals.insert(c.id);
            update_base(&mut self.crystals, c.id, (c.x, c.y), step_sec);
        }
        self.crystals.retain(|id, _| live_crystals.contains(id));

        let mut live_keys = HashSet::new();
        let mut turret_positions: Vec<(BuildingKey, f32, f32)> = Vec::new();
        let my_pid = input.my_id.unwrap_or(0);

        for (&slot, b) in input.my_base.buildings() {
            let key = building_key(my_pid, slot);
            live_keys.insert(key);
            self.record_building_hp(key, b.hp);
            if b.kind == BuildingKind::Turret {
                let (cx, cy) = grid::axial_to_pixel(slot.coord(), input.hex_size);
                turret_positions.push((key, input.my_origin.0 + cx, input.my_origin.1 + cy));
            }
        }
        for other in input.other_bases {
            for b in &other.buildings {
                if let Some(slot) = net::decode_slot(b.slot) {
                    let key = building_key(other.player_id, slot);
                    live_keys.insert(key);
                    self.record_building_hp(key, b.hp);
                    if net::decode_building_kind(b.kind) == BuildingKind::Turret {
                        let (cx, cy) = grid::axial_to_pixel(slot.coord(), input.hex_size);
                        turret_positions.push((key, other.x + cx, other.y + cy));
                    }
                }
            }
        }
        self.hits.retain(|k, _| live_keys.contains(k));
        self.turrets.retain(|k, _| live_keys.contains(k));

        // По выстрелам Турелей запоминаем целевой угол ближайшей Турели.
        for shot in input.shots {
            if !net::is_turret_weapon(shot.weapon_type) {
                continue;
            }
            let mut best: Option<(BuildingKey, f32)> = None;
            for &(key, tx, ty) in &turret_positions {
                let dist = (tx - shot.from_x).hypot(ty - shot.from_y);
                if dist <= input.hex_size && best.is_none_or(|(_, d)| dist < d) {
                    best = Some((key, dist));
                }
            }
            if let Some((key, _)) = best {
                let target = (shot.to_y - shot.from_y).atan2(shot.to_x - shot.from_x);
                self.turrets
                    .entry(key)
                    .and_modify(|t| t.target = target)
                    .or_insert(TurretAngle { current: target, target });
            }
        }
    }

    /// Продвигает все 60 FPS интерполяции, углы и вспышки урона на `dt_sec`.
    pub fn step(&mut self, dt_sec: f32) {
        self.anim_time = (self.anim_time + dt_sec) % 3600.0;
        let heading_alpha = 1.0 - (-HEADING_TURN_SPEED * dt_sec).exp();
        let turn_alpha = 1.0 - (-TURRET_TURN_SPEED * dt_sec).exp();

        for base in self.bases.values_mut() {
            base.step(dt_sec);
        }
        for crystal in self.crystals.values_mut() {
            crystal.step(dt_sec);
        }
        for d in self.drones.values_mut() {
            let (dx, dy) = d.pos.step(dt_sec);
            if dx.hypot(dy) > HEADING_MIN_STEP {
                d.heading = lerp_angle(d.heading, dy.atan2(dx), heading_alpha);
            }
        }
        for turret in self.turrets.values_mut() {
            turret.current = lerp_angle(turret.current, turret.target, turn_alpha);
        }
        for hit in self.hits.values_mut() {
            if hit.flash_sec > 0.0 {
                hit.flash_sec = (hit.flash_sec - dt_sec).max(0.0);
            }
        }
    }

    fn record_building_hp(&mut self, key: BuildingKey, hp: f32) {
        match self.hits.get_mut(&key) {
            Some(state) => {
                if hp + 0.5 < state.last_hp {
                    state.flash_sec = BUILDING_HIT_SEC;
                    state.phase = (self.anim_time * 13.7 + key.1 as f32) % TAU;
                }
                state.last_hp = hp;
            }
            None => {
                self.hits.insert(key, BuildingHitState { last_hp: hp, flash_sec: 0.0, phase: 0.0 });
            }
        }
    }
}

pub fn building_key(player_id: u32, slot: SlotId) -> BuildingKey {
    let c = slot.coord();
    let rh = match slot {
        SlotId::Full(_) => -1,
        SlotId::Rhombus(_, s) => s as i8,
    };
    (player_id, c.q, c.r, rh)
}

fn update_base(map: &mut HashMap<u32, SmoothedPos>, id: u32, target: (f32, f32), step_sec: f32) {
    match map.get_mut(&id) {
        Some(entry) => entry.set_target(target, step_sec),
        None => {
            map.insert(id, SmoothedPos::new(target));
        }
    }
}

fn lerp_angle(current: f32, target: f32, alpha: f32) -> f32 {
    let mut diff = (target - current) % TAU;
    if diff > PI {
        diff -= TAU;
    } else if diff < -PI {
        diff += TAU;
    }
    current + diff * alpha
}
