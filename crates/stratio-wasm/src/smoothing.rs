//! 60 FPS визуальное сглаживание и анимационное состояние в Rust (`stratio-wasm`):
//! адаптивный буфер интерполяции (~110 мс, 2–3 снапшота) с мягкой подстройкой скорости
//! воспроизведения `[0.85x; 1.35x]`, CTRV-экстраполяция по дуге при опустошении буфера,
//! экспоненциальное гашение `visual_offset` после разрывов связи, курс дронов, доворот
//! стволов Турелей и тряска/вспышка зданий при уроне.
//! Живёт строго в Rust, чтобы в TypeScript не было никакой расчётной/анимационной логики.

use std::collections::{HashMap, HashSet, VecDeque};
use std::f32::consts::{FRAC_PI_2, TAU};

use stratio_core::arena;
use stratio_core::building::BaseGrid;
use stratio_protocol::{BaseSnapshot, CrystalSnapshot, DroneSnapshot, HitscanShot};
use stratio_types::{BuildingKind, SlotId};

use crate::net;

/// Длительность одного серверного тика (`20` Гц).
const SERVER_TICK_SEC: f32 = 0.05;
/// Целевая глубина буфера интерполяции (с): ~2–3 снапшота против обычного TCP-джиттера.
const TARGET_BUFFER_SEC: f32 = 0.11;
/// Максимальное допустимое отставание `render_time` (с), после которого буфер пересинхронизируется.
const MAX_BUFFER_SEC: f32 = 0.40;
/// Диапазон мягкой подстройки скорости воспроизведения буфера.
const MIN_PLAYBACK_RATE: f32 = 0.85;
const MAX_PLAYBACK_RATE: f32 = 1.35;
/// Коэффициент пропорциональной подстройки скорости от ошибки заполнения буфера.
const BUFFER_GAIN: f32 = 2.5;
/// Длительность CTRV-движения на полной скорости при потере пакетов (с).
const CTRV_FULL_SPEED_SEC: f32 = 0.60;
/// Длительность плавного торможения к нулю после `CTRV_FULL_SPEED_SEC` (с).
const CTRV_BRAKE_SEC: f32 = 0.40;
/// Порог скорости (px/с), ниже которого угловая скорость `omega` обнуляется.
const MIN_SPEED_FOR_OMEGA: f32 = 10.0;
/// Ограничение угловой скорости дуги CTRV (рад/с).
const MAX_OMEGA_RAD_PER_SEC: f32 = 1.5;
/// Коэффициент экспоненциального сглаживания `omega` по новым снапшотам.
const OMEGA_SMOOTH_ALPHA: f32 = 0.35;
/// Постоянная времени экспоненциального гашения `visual_offset` (с).
const VISUAL_OFFSET_TAU_SEC: f32 = 0.08;
/// Порог мгновенного снапа ТОЛЬКО для баз (Гиперпрыжок, чтобы база не «летела» через карту).
const BASE_TELEPORT_SNAP_DIST: f32 = 220.0;
/// Минимальное смещение дрона за кадр для обновления его угла курса (px).
const HEADING_MIN_STEP: f32 = 0.20;
/// Скорость плавного доворота курса дрона и ствола Турели (рад/с).
const HEADING_TURN_SPEED: f32 = 16.0;
const TURRET_TURN_SPEED: f32 = 14.0;
/// Длительность тряски и вспышки здания при получении урона (с).
const BUILDING_HIT_SEC: f32 = 0.22;
/// Амплитуда тряски здания при попадании (px).
const BUILDING_SHAKE_PX: f32 = 3.5;
/// Длительность плавного проявления нового дрона после выхода из буфера спавна (с).
const SPAWN_FADE_SEC: f32 = 0.20;
/// Сколько последних снапшотов сохраняем даже после ухода `render_time` (для оценки скорости/дуги).
const MIN_HISTORY_SAMPLES: usize = 3;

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

#[derive(Clone, Copy)]
struct Sample {
    t: f32,
    x: f32,
    y: f32,
}

/// Буферизованная позиция с CTRV-кинематикой (скорость + направление + угловая скорость)
/// и мягким `visual_offset` для бесшовного возврата после провала связи.
#[derive(Clone)]
struct SmoothedPos {
    samples: VecDeque<Sample>,
    born_at: f32,
    cur: (f32, f32),
    visual_offset: (f32, f32),
    speed: f32,
    dir: f32,
    extrap_dir: f32,
    omega: f32,
    has_vel: bool,
}

impl SmoothedPos {
    fn new(t: f32, pos: (f32, f32)) -> Self {
        let mut samples = VecDeque::with_capacity(6);
        samples.push_back(Sample { t, x: pos.0, y: pos.1 });
        Self {
            samples,
            born_at: t,
            cur: pos,
            visual_offset: (0.0, 0.0),
            speed: 0.0,
            dir: 0.0,
            extrap_dir: 0.0,
            omega: 0.0,
            has_vel: false,
        }
    }

    /// Время первого снапшота (сохраняется даже после `pop_front()` из буфера).
    fn birth_time(&self) -> f32 {
        self.born_at
    }

    /// Начальный курс по первым двум семплам, чтобы новый дрон сразу смотрел по движению.
    fn initial_heading(&self) -> Option<f32> {
        let first = self.samples.front()?;
        let second = self.samples.get(1)?;
        let dx = second.x - first.x;
        let dy = second.y - first.y;
        (dx.hypot(dy) > 1e-4).then(|| dy.atan2(dx))
    }

    fn drawn_pos(&self) -> (f32, f32) {
        (self.cur.0 + self.visual_offset.0, self.cur.1 + self.visual_offset.1)
    }

    /// Добавляет новый серверный снапшот `(t, pos)`, обновляет CTRV-кинематику и при необходимости
    /// перекладывает разрыв в `visual_offset` (мгновенный снап разрешён только для баз).
    fn push_sample(
        &mut self,
        t: f32,
        pos: (f32, f32),
        render_time: f32,
        reanchor_offset: bool,
        snap_on_teleport: bool,
    ) {
        if snap_on_teleport && (pos.0 - self.cur.0).hypot(pos.1 - self.cur.1) > BASE_TELEPORT_SNAP_DIST {
            *self = Self::new(t, pos);
            return;
        }

        let old_drawn = self.drawn_pos();
        if let Some(prev) = self.samples.back().copied() {
            let dt = (t - prev.t).max(SERVER_TICK_SEC);
            let vx = (pos.0 - prev.x) / dt;
            let vy = (pos.1 - prev.y) / dt;
            let new_speed = vx.hypot(vy);
            let new_dir = vy.atan2(vx);

            if new_speed < MIN_SPEED_FOR_OMEGA {
                self.omega = 0.0;
            } else if self.has_vel && self.speed >= MIN_SPEED_FOR_OMEGA {
                let raw_omega = arena::shortest_angle_diff(self.dir, new_dir) / dt;
                let smoothed = self.omega + (raw_omega - self.omega) * OMEGA_SMOOTH_ALPHA;
                self.omega = smoothed.clamp(-MAX_OMEGA_RAD_PER_SEC, MAX_OMEGA_RAD_PER_SEC);
            } else {
                self.omega = 0.0;
            }

            self.speed = new_speed;
            self.dir = new_dir;
            self.extrap_dir = new_dir;
            self.has_vel = true;
        }

        self.samples.push_back(Sample { t, x: pos.0, y: pos.1 });
        while self.samples.len() > MIN_HISTORY_SAMPLES
            && self.samples.front().is_some_and(|s| s.t < render_time - SERVER_TICK_SEC)
        {
            self.samples.pop_front();
        }

        if reanchor_offset {
            let target_cur = self.sample_at(render_time);
            self.visual_offset = (old_drawn.0 - target_cur.0, old_drawn.1 - target_cur.1);
            self.cur = target_cur;
        }
    }

    /// Линейно интерполирует позицию из буфера снапшотов на момент времени `t`.
    fn sample_at(&self, t: f32) -> (f32, f32) {
        let Some(first) = self.samples.front() else {
            return self.cur;
        };
        if t <= first.t || self.samples.len() == 1 {
            return (first.x, first.y);
        }
        let mut prev = *first;
        for &next in self.samples.iter().skip(1) {
            if t <= next.t {
                let span = (next.t - prev.t).max(1e-5);
                let alpha = ((t - prev.t) / span).clamp(0.0, 1.0);
                return (
                    prev.x + (next.x - prev.x) * alpha,
                    prev.y + (next.y - prev.y) * alpha,
                );
            }
            prev = next;
        }
        (prev.x, prev.y)
    }

    /// Продвигает позицию на кадр: либо интерполяция по `render_time`, либо CTRV-дуга при пустом буфере.
    /// Возвращает фактическое смещение отрисованной позиции `(dx, dy)` за этот кадр.
    fn step(&mut self, dt_sec: f32, render_time: f32, extrapolating: bool, extrap_time: f32) -> (f32, f32) {
        let old_drawn = self.drawn_pos();
        if extrapolating {
            let speed_scale = if extrap_time <= CTRV_FULL_SPEED_SEC {
                1.0
            } else {
                (1.0 - (extrap_time - CTRV_FULL_SPEED_SEC) / CTRV_BRAKE_SEC).max(0.0)
            };
            let eff_speed = self.speed * speed_scale;
            self.extrap_dir += self.omega * dt_sec * speed_scale;
            self.cur.0 += eff_speed * self.extrap_dir.cos() * dt_sec;
            self.cur.1 += eff_speed * self.extrap_dir.sin() * dt_sec;
        } else {
            self.cur = self.sample_at(render_time);
            self.extrap_dir = self.dir;
        }

        let decay = (-dt_sec / VISUAL_OFFSET_TAU_SEC).exp();
        self.visual_offset.0 *= decay;
        self.visual_offset.1 *= decay;
        if self.visual_offset.0.abs() < 0.01 {
            self.visual_offset.0 = 0.0;
        }
        if self.visual_offset.1.abs() < 0.01 {
            self.visual_offset.1 = 0.0;
        }

        let new_drawn = self.drawn_pos();
        (new_drawn.0 - old_drawn.0, new_drawn.1 - old_drawn.1)
    }
}

#[derive(Clone)]
struct SmoothedDrone {
    pos: SmoothedPos,
    heading: f32,
    revealed: bool,
    spawn_age: f32,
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
    latest_server_time: f32,
    render_time: f32,
    extrap_time: f32,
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
        self.latest_server_time = 0.0;
        self.render_time = 0.0;
        self.extrap_time = 0.0;
        self.bases.clear();
        self.drones.clear();
        self.crystals.clear();
        self.turrets.clear();
        self.hits.clear();
    }

    pub fn base_pos(&self, player_id: u32, fallback: (f32, f32)) -> (f32, f32) {
        self.bases.get(&player_id).map_or(fallback, SmoothedPos::drawn_pos)
    }

    pub fn crystal_pos(&self, crystal_id: u32, fallback: (f32, f32)) -> (f32, f32) {
        self.crystals.get(&crystal_id).map_or(fallback, SmoothedPos::drawn_pos)
    }

    pub fn drone_state(&self, drone_id: u32, fallback: (f32, f32)) -> (f32, f32, f32) {
        self.drones.get(&drone_id).map_or((fallback.0, fallback.1, -FRAC_PI_2), |d| {
            let (x, y) = d.pos.drawn_pos();
            (x, y, d.heading)
        })
    }

    pub fn is_drone_revealed(&self, drone_id: u32) -> bool {
        self.drones.get(&drone_id).is_none_or(|d| d.revealed)
    }

    pub fn drone_spawn_progress(&self, drone_id: u32) -> f32 {
        self.drones
            .get(&drone_id)
            .map_or(1.0, |d| (d.spawn_age / SPAWN_FADE_SEC).clamp(0.0, 1.0))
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

    /// Синхронизирует живые ID баз/дронов, буфер интерполяции, урон по зданиям и поворот Турелей.
    /// Повторный вызов на том же `server_tick` (например, при `ActionError`) не трогает позиции и скорости.
    pub fn sync(&mut self, input: SyncInput<'_>) {
        if self.last_tick != Some(input.server_tick) {
            self.sync_positions(&input);
        }
        self.sync_buildings_and_turrets(&input);
    }

    /// Продвигает все 60 FPS интерполяции, углы и вспышки урона на `dt_sec`.
    pub fn step(&mut self, dt_sec: f32) {
        self.anim_time = (self.anim_time + dt_sec) % 3600.0;
        let heading_alpha = 1.0 - (-HEADING_TURN_SPEED * dt_sec).exp();
        let turn_alpha = 1.0 - (-TURRET_TURN_SPEED * dt_sec).exp();

        let extrapolating = if self.last_tick.is_none() {
            false
        } else {
            let lead = self.latest_server_time - self.render_time;
            if lead > 0.0 {
                // Мягко меняем скорость воспроизведения [0.85x; 1.35x] к целевой глубине буфера ~110 мс.
                let err = lead - TARGET_BUFFER_SEC;
                let rate = (1.0 + err * BUFFER_GAIN).clamp(MIN_PLAYBACK_RATE, MAX_PLAYBACK_RATE);
                self.render_time = (self.render_time + dt_sec * rate).min(self.latest_server_time);
                self.extrap_time = 0.0;
                false
            } else {
                self.extrap_time += dt_sec;
                true
            }
        };

        for base in self.bases.values_mut() {
            base.step(dt_sec, self.render_time, extrapolating, self.extrap_time);
        }
        for crystal in self.crystals.values_mut() {
            crystal.step(dt_sec, self.render_time, extrapolating, self.extrap_time);
        }
        for d in self.drones.values_mut() {
            let (dx, dy) = d.pos.step(dt_sec, self.render_time, extrapolating, self.extrap_time);
            if !d.revealed {
                // Показываем новый дрон только когда `render_time` догнал его `born_at`:
                // в буфере уже есть 2+ семпла, поэтому дрон сразу движется и смотрит по курсу.
                if self.render_time >= d.pos.birth_time() {
                    d.revealed = true;
                    if let Some(heading) = d.pos.initial_heading() {
                        d.heading = heading;
                    }
                }
            } else {
                d.spawn_age = (d.spawn_age + dt_sec).min(SPAWN_FADE_SEC);
                if dx.hypot(dy) > HEADING_MIN_STEP {
                    d.heading = lerp_angle(d.heading, dy.atan2(dx), heading_alpha);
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

    fn sync_positions(&mut self, input: &SyncInput<'_>) {
        let server_time = input.server_tick as f32 * SERVER_TICK_SEC;
        let was_empty = self.last_tick.is_none();
        let tick_reset = self.last_tick.is_some_and(|prev| input.server_tick < prev);
        let was_extrapolating = self.extrap_time > 0.0;

        self.last_tick = Some(input.server_tick);
        self.latest_server_time = server_time;

        let resynced = was_empty
            || tick_reset
            || (self.latest_server_time - self.render_time) > MAX_BUFFER_SEC;
        if resynced {
            self.render_time = server_time - TARGET_BUFFER_SEC;
            self.extrap_time = 0.0;
        } else if was_extrapolating {
            // Подтягиваем время рендера к целевой глубине буфера, чтобы `reanchor` не откатывал
            // дрон назад к старому `render_time` позади CTRV-позиции.
            self.render_time = self.render_time.max(server_time - TARGET_BUFFER_SEC);
            self.extrap_time = 0.0;
        }
        if tick_reset {
            self.bases.clear();
            self.drones.clear();
            self.crystals.clear();
        }
        let reanchor = !was_empty && (was_extrapolating || resynced);

        let mut live_bases = HashSet::with_capacity(input.other_bases.len() + 1);
        if let Some(id) = input.my_id {
            live_bases.insert(id);
            update_pos(&mut self.bases, id, server_time, input.my_origin, self.render_time, reanchor, true);
        }
        for other in input.other_bases {
            live_bases.insert(other.player_id);
            update_pos(&mut self.bases, other.player_id, server_time, (other.x, other.y), self.render_time, reanchor, true);
        }
        self.bases.retain(|id, _| live_bases.contains(id));

        let mut live_drones = HashSet::with_capacity(input.drones.len());
        for d in input.drones {
            live_drones.insert(d.id);
            match self.drones.get_mut(&d.id) {
                Some(entry) => {
                    entry.pos.push_sample(server_time, (d.x, d.y), self.render_time, reanchor, false);
                }
                None => {
                    let born_during_match = !was_empty && !tick_reset;
                    self.drones.insert(
                        d.id,
                        SmoothedDrone {
                            pos: SmoothedPos::new(server_time, (d.x, d.y)),
                            heading: -FRAC_PI_2,
                            revealed: !born_during_match,
                            spawn_age: if born_during_match { 0.0 } else { SPAWN_FADE_SEC },
                        },
                    );
                }
            }
        }
        self.drones.retain(|id, _| live_drones.contains(id));

        let mut live_crystals = HashSet::with_capacity(input.crystals.len());
        for c in input.crystals {
            live_crystals.insert(c.id);
            update_pos(&mut self.crystals, c.id, server_time, (c.x, c.y), self.render_time, reanchor, false);
        }
        self.crystals.retain(|id, _| live_crystals.contains(id));
    }

    fn sync_buildings_and_turrets(&mut self, input: &SyncInput<'_>) {
        let mut live_keys = HashSet::new();
        let mut turret_positions: Vec<(BuildingKey, f32, f32)> = Vec::new();
        let my_pid = input.my_id.unwrap_or(0);

        for (&slot, b) in input.my_base.buildings() {
            let key = building_key(my_pid, slot);
            live_keys.insert(key);
            self.record_building_hp(key, b.hp);
            if b.kind == BuildingKind::Turret {
                let (tx, ty) = arena::slot_world_pos(input.my_origin.0, input.my_origin.1, slot, input.hex_size);
                turret_positions.push((key, tx, ty));
            }
        }
        for other in input.other_bases {
            for b in &other.buildings {
                let key = building_key(other.player_id, b.slot);
                live_keys.insert(key);
                self.record_building_hp(key, b.hp);
                if b.kind == BuildingKind::Turret {
                    let (tx, ty) = arena::slot_world_pos(other.x, other.y, b.slot, input.hex_size);
                    turret_positions.push((key, tx, ty));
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

fn update_pos(
    map: &mut HashMap<u32, SmoothedPos>,
    id: u32,
    t: f32,
    pos: (f32, f32),
    render_time: f32,
    reanchor: bool,
    snap_on_teleport: bool,
) {
    match map.get_mut(&id) {
        Some(entry) => entry.push_sample(t, pos, render_time, reanchor, snap_on_teleport),
        None => {
            map.insert(id, SmoothedPos::new(t, pos));
        }
    }
}

fn lerp_angle(current: f32, target: f32, alpha: f32) -> f32 {
    current + arena::shortest_angle_diff(current, target) * alpha
}
