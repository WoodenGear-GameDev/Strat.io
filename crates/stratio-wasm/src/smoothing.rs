//! 60 FPS визуальное сглаживание и анимационное состояние в Rust (`stratio-wasm`):
//! позиции баз и дронов, курс Рейдера, доворот стволов Турелей и тряска/вспышка зданий при уроне.
//! Живёт строго в Rust, чтобы в TypeScript не было никакой расчётной/анимационной логики.

use std::collections::{HashMap, HashSet};
use std::f32::consts::{FRAC_PI_2, PI, TAU};

use stratio_core::building::BaseGrid;
use stratio_core::grid;
use stratio_core::types::{BuildingKind, SlotId};
use stratio_protocol::{BaseSnapshot, DroneSnapshot, HitscanShot};

use crate::net;

/// Скорость экспоненциального подтягивания позиций (комфортно при пинге 200+ мс).
const SMOOTH_SPEED: f32 = 16.0;
/// Порог мгновенного снапа (спавн или Гиперпрыжок, чтобы база не «летела» через всю карту).
const SMOOTH_SNAP_DIST: f32 = 220.0;
/// Порог дотягивания до точной серверной координаты (px).
const SMOOTH_EPSILON: f32 = 0.25;
/// Минимальное смещение дрона для обновления его угла курса (px).
const HEADING_MIN_STEP: f32 = 0.35;
/// Скорость плавного доворота ствола Турели к последнему выстрелу (рад/с).
const TURRET_TURN_SPEED: f32 = 14.0;
/// Длительность тряски и вспышки здания при получении урона (с).
const BUILDING_HIT_SEC: f32 = 0.22;
/// Амплитуда тряски здания при попадании (px).
const BUILDING_SHAKE_PX: f32 = 3.5;

/// Срез состояния мира для синхронизации `VisualSmoother` после снапшота.
pub struct SyncInput<'a> {
    pub my_id: Option<u32>,
    pub my_origin: (f32, f32),
    pub my_base: &'a BaseGrid,
    pub other_bases: &'a [BaseSnapshot],
    pub drones: &'a [DroneSnapshot],
    pub shots: &'a [HitscanShot],
    pub hex_size: f32,
}

/// Уникальный ключ здания для трекинга угла Турели и вспышки урона: `(player_id, q, r, rhombus)`.
pub type BuildingKey = (u32, i32, i32, i8);

#[derive(Clone, Copy)]
struct SmoothedDrone {
    x: f32,
    y: f32,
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
    bases: HashMap<u32, (f32, f32)>,
    drones: HashMap<u32, SmoothedDrone>,
    turrets: HashMap<BuildingKey, TurretAngle>,
    hits: HashMap<BuildingKey, BuildingHitState>,
}

impl VisualSmoother {
    pub fn clear(&mut self) {
        self.anim_time = 0.0;
        self.bases.clear();
        self.drones.clear();
        self.turrets.clear();
        self.hits.clear();
    }

    pub fn base_pos(&self, player_id: u32, fallback: (f32, f32)) -> (f32, f32) {
        self.bases.get(&player_id).copied().unwrap_or(fallback)
    }

    pub fn drone_state(&self, drone_id: u32, fallback: (f32, f32)) -> (f32, f32, f32) {
        self.drones
            .get(&drone_id)
            .map_or((fallback.0, fallback.1, -FRAC_PI_2), |d| (d.x, d.y, d.heading))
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

    /// Синхронизирует живые ID баз/дронов, отслеживает урон по зданиям и поворот Турелей по выстрелам.
    pub fn sync(&mut self, input: SyncInput<'_>) {
        let mut live_bases = HashSet::with_capacity(input.other_bases.len() + 1);
        if let Some(id) = input.my_id {
            live_bases.insert(id);
            snap_base_if_far(&mut self.bases, id, input.my_origin);
        }
        for other in input.other_bases {
            live_bases.insert(other.player_id);
            snap_base_if_far(&mut self.bases, other.player_id, (other.x, other.y));
        }
        self.bases.retain(|id, _| live_bases.contains(id));

        let mut live_drones = HashSet::with_capacity(input.drones.len());
        for d in input.drones {
            live_drones.insert(d.id);
            match self.drones.get_mut(&d.id) {
                Some(cur) if (d.x - cur.x).hypot(d.y - cur.y) > SMOOTH_SNAP_DIST => {
                    cur.x = d.x;
                    cur.y = d.y;
                }
                None => {
                    self.drones.insert(d.id, SmoothedDrone { x: d.x, y: d.y, heading: -FRAC_PI_2 });
                }
                _ => {}
            }
        }
        self.drones.retain(|id, _| live_drones.contains(id));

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

    /// Продвигает все 60 FPS сглаживания и таймеры на `dt_sec`.
    pub fn step(
        &mut self,
        dt_sec: f32,
        my_id: Option<u32>,
        my_origin: (f32, f32),
        other_bases: &[BaseSnapshot],
        drones: &[DroneSnapshot],
    ) {
        self.anim_time = (self.anim_time + dt_sec) % 3600.0;
        let alpha = 1.0 - (-SMOOTH_SPEED * dt_sec).exp();
        let turn_alpha = 1.0 - (-TURRET_TURN_SPEED * dt_sec).exp();

        if let Some(id) = my_id {
            lerp_base(&mut self.bases, id, my_origin, alpha);
        }
        for other in other_bases {
            lerp_base(&mut self.bases, other.player_id, (other.x, other.y), alpha);
        }
        for d in drones {
            if let Some(cur) = self.drones.get_mut(&d.id) {
                let dx = d.x - cur.x;
                let dy = d.y - cur.y;
                let dist = dx.hypot(dy);
                if dist > HEADING_MIN_STEP {
                    let target_heading = dy.atan2(dx);
                    cur.heading = lerp_angle(cur.heading, target_heading, alpha);
                }
                if dist <= SMOOTH_EPSILON {
                    cur.x = d.x;
                    cur.y = d.y;
                } else {
                    cur.x += dx * alpha;
                    cur.y += dy * alpha;
                }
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

fn snap_base_if_far(map: &mut HashMap<u32, (f32, f32)>, id: u32, target: (f32, f32)) {
    match map.get_mut(&id) {
        Some(pos) if (target.0 - pos.0).hypot(target.1 - pos.1) > SMOOTH_SNAP_DIST => *pos = target,
        None => {
            map.insert(id, target);
        }
        _ => {}
    }
}

fn lerp_base(map: &mut HashMap<u32, (f32, f32)>, id: u32, target: (f32, f32), alpha: f32) {
    let Some(pos) = map.get_mut(&id) else {
        return;
    };
    let dx = target.0 - pos.0;
    let dy = target.1 - pos.1;
    if dx.hypot(dy) <= SMOOTH_EPSILON {
        *pos = target;
    } else {
        pos.0 += dx * alpha;
        pos.1 += dy * alpha;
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
