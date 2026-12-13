//! 60 FPS визуальное сглаживание позиций баз и дронов между 20 Гц снапшотами сервера.
//! Живёт строго в Rust (`stratio-wasm`), чтобы в TypeScript не было игровой/анимационной логики.

use std::collections::{HashMap, HashSet};

use stratio_protocol::{BaseSnapshot, DroneSnapshot};

/// Скорость экспоненциального подтягивания позиций (комфортно при пинге 200+ мс).
const SMOOTH_SPEED: f32 = 16.0;
/// Порог мгновенного снапа (спавн или Гиперпрыжок, чтобы база не «летела» через всю карту).
const SMOOTH_SNAP_DIST: f32 = 220.0;
/// Порог дотягивания до точной серверной координаты (px).
const SMOOTH_EPSILON: f32 = 0.25;

/// Хранит текущие визуально сглаженные координаты всех видимых баз и дронов.
#[derive(Default)]
pub struct VisualSmoother {
    bases: HashMap<u32, (f32, f32)>,
    drones: HashMap<u32, (f32, f32)>,
}

impl VisualSmoother {
    pub fn clear(&mut self) {
        self.bases.clear();
        self.drones.clear();
    }

    pub fn base_pos(&self, player_id: u32, fallback: (f32, f32)) -> (f32, f32) {
        self.bases.get(&player_id).copied().unwrap_or(fallback)
    }

    pub fn drone_pos(&self, drone_id: u32, fallback: (f32, f32)) -> (f32, f32) {
        self.drones.get(&drone_id).copied().unwrap_or(fallback)
    }

    /// Синхронизирует набор живых ID после снапшота и мгновенно снапит новые объекты и прыжки > 220 px.
    pub fn sync(
        &mut self,
        my_id: Option<u32>,
        my_origin: (f32, f32),
        other_bases: &[BaseSnapshot],
        drones: &[DroneSnapshot],
    ) {
        let mut live_bases = HashSet::with_capacity(other_bases.len() + 1);
        if let Some(id) = my_id {
            live_bases.insert(id);
            snap_if_new_or_far(&mut self.bases, id, my_origin);
        }
        for other in other_bases {
            live_bases.insert(other.player_id);
            snap_if_new_or_far(&mut self.bases, other.player_id, (other.x, other.y));
        }
        self.bases.retain(|id, _| live_bases.contains(id));

        let mut live_drones = HashSet::with_capacity(drones.len());
        for d in drones {
            live_drones.insert(d.id);
            snap_if_new_or_far(&mut self.drones, d.id, (d.x, d.y));
        }
        self.drones.retain(|id, _| live_drones.contains(id));
    }

    /// Продвигает сглаживание на `dt_sec`. Возвращает `true`, если хотя бы одна база сдвинулась.
    pub fn step(
        &mut self,
        dt_sec: f32,
        my_id: Option<u32>,
        my_origin: (f32, f32),
        other_bases: &[BaseSnapshot],
        drones: &[DroneSnapshot],
    ) -> bool {
        let alpha = 1.0 - (-SMOOTH_SPEED * dt_sec).exp();
        let mut any_base_moved = false;

        if let Some(id) = my_id
            && lerp_entry(&mut self.bases, id, my_origin, alpha)
        {
            any_base_moved = true;
        }
        for other in other_bases {
            if lerp_entry(&mut self.bases, other.player_id, (other.x, other.y), alpha) {
                any_base_moved = true;
            }
        }
        for d in drones {
            lerp_entry(&mut self.drones, d.id, (d.x, d.y), alpha);
        }
        any_base_moved
    }
}

fn snap_if_new_or_far(map: &mut HashMap<u32, (f32, f32)>, id: u32, target: (f32, f32)) {
    match map.get_mut(&id) {
        Some(pos) if (target.0 - pos.0).hypot(target.1 - pos.1) > SMOOTH_SNAP_DIST => *pos = target,
        None => {
            map.insert(id, target);
        }
        _ => {}
    }
}

fn lerp_entry(map: &mut HashMap<u32, (f32, f32)>, id: u32, target: (f32, f32), alpha: f32) -> bool {
    let Some(pos) = map.get_mut(&id) else {
        return false;
    };
    let dx = target.0 - pos.0;
    let dy = target.1 - pos.1;
    if dx.hypot(dy) <= SMOOTH_EPSILON {
        if *pos != target {
            *pos = target;
            return true;
        }
        return false;
    }
    pos.0 += dx * alpha;
    pos.1 += dy * alpha;
    true
}
