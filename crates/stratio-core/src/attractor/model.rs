//! Модель разрушаемого Аттрактора с HP и алгоритм выбора кольца/точки его появления.
//! Опирается на docs/architecture.md §9: до 2 активных Аттракторов, 20-секундный телеграф
//! и 4-ступенчатый взвешенный выбор кольца по количеству игроков.

use std::collections::BTreeMap;
use std::f32::consts::TAU;

use crate::config::BalanceConfig;

/// Сколько случайных точек-кандидатов проверяем внутри кольца, выбирая самую свободную.
const SPAWN_CANDIDATES: usize = 16;

/// Разрушаемая PvE-структура с собственным запасом HP и телеграфом появления.
pub struct Attractor {
    pub id: u32,
    /// Индекс кольца: `0` = Кольцо 1, `1` = Кольцо 2, `2` = Кольцо 3.
    pub ring: u8,
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    pub hp: f32,
    pub max_hp: f32,
    /// Сколько секунд осталось до завершения телеграфа (`> 0.0` — неуязвим, `0.0` — активен).
    pub telegraph_remaining_sec: f32,
    /// Накопленный урон каждого участника (`player_id -> урон`) для дележа награды `75% / 25%`.
    pub damage_by_player: BTreeMap<u32, f32>,
    /// Идентификатор игрока, нанёсшего последний удар (для бонуса `25%` добившему).
    pub last_hitter_id: Option<u32>,
}

impl Attractor {
    /// Создаёт новый Аттрактор в состоянии `20`-секундного телеграфа с HP выбранного кольца.
    pub fn new(id: u32, ring: u8, x: f32, y: f32, balance: &BalanceConfig) -> Self {
        let cfg = &balance.pve.attractor;
        let ring_idx = (ring.min(2)) as usize;
        let max_hp = cfg.hp_by_ring[ring_idx];
        Self {
            id,
            ring: ring_idx as u8,
            x,
            y,
            radius: cfg.radius,
            hp: max_hp,
            max_hp,
            telegraph_remaining_sec: cfg.telegraph_sec,
            damage_by_player: BTreeMap::new(),
            last_hitter_id: None,
        }
    }

    /// Возвращает `true`, если телеграф уже закончился и Аттрактор ещё жив (его можно атаковать).
    pub fn is_active(&self) -> bool {
        self.telegraph_remaining_sec <= 0.0 && self.hp > 0.0
    }

    /// Уменьшает таймер телеграфа на `dt_sec`, не опуская его ниже `0.0`.
    pub fn step_telegraph(&mut self, dt_sec: f32) {
        if self.telegraph_remaining_sec > 0.0 {
            self.telegraph_remaining_sec = (self.telegraph_remaining_sec - dt_sec).max(0.0);
        }
    }
}

/// Выбирает кольцо (`0..=2`) для спавна нового Аттрактора по 4-ступенчатому приоритету:
/// 1) занятые игроками кольца без маяка (вес = число игроков);
/// 2) любые занятые игроками кольца (вес = число игроков);
/// 3) любые свободные от маяка кольца (равные веса `1`);
/// 4) равномерно по всем 3 кольцам `[1, 1, 1]`.
pub fn pick_spawn_ring(players_in_ring: [usize; 3], has_attractor: [bool; 3], seed: u64) -> u8 {
    let mut weights = [0usize; 3];
    for i in 0..3 {
        if players_in_ring[i] > 0 && !has_attractor[i] {
            weights[i] = players_in_ring[i];
        }
    }
    if weights.iter().sum::<usize>() > 0 {
        return pick_weighted_ring(weights, seed);
    }

    if players_in_ring.iter().sum::<usize>() > 0 {
        return pick_weighted_ring(players_in_ring, seed);
    }

    for i in 0..3 {
        if !has_attractor[i] {
            weights[i] = 1;
        }
    }
    if weights.iter().sum::<usize>() > 0 {
        return pick_weighted_ring(weights, seed);
    }

    pick_weighted_ring([1, 1, 1], seed)
}

/// Подбирает самую свободную точку внутри кольца `ring` (`0..=2`) с отступом от границ кольца.
/// Из `SPAWN_CANDIDATES` случайных точек выбирается та, у которой максимальна минимальная
/// дистанция до всех существующих баз и Аттракторов (`occupied`).
pub fn pick_spawn_position(
    ring: u8,
    occupied: &[(f32, f32)],
    balance: &BalanceConfig,
    mut seed: u64,
) -> (f32, f32) {
    let (min_r, max_r) = ring_radial_bounds(ring, balance);
    let mut best_pos = (min_r, 0.0);
    let mut best_min_dist_sq = -1.0f32;

    for _ in 0..SPAWN_CANDIDATES {
        // Для равномерного распределения по площади кольца радиус берётся через `sqrt` от `r^2`.
        let u_r = next_f32_01(&mut seed);
        let u_angle = next_f32_01(&mut seed);
        let r_sq = min_r * min_r + u_r * (max_r * max_r - min_r * min_r);
        let r = r_sq.sqrt();
        let angle = u_angle * TAU;
        let x = r * angle.cos();
        let y = r * angle.sin();

        let min_dist_sq = occupied
            .iter()
            .map(|&(ox, oy)| {
                let dx = x - ox;
                let dy = y - oy;
                dx * dx + dy * dy
            })
            .fold(f32::INFINITY, f32::min);

        if min_dist_sq > best_min_dist_sq {
            best_min_dist_sq = min_dist_sq;
            best_pos = (x, y);
        }
    }

    best_pos
}

/// Возвращает допустимый диапазон радиусов `(min_r, max_r)` для спавна Аттрактора в кольце `0..=2`.
fn ring_radial_bounds(ring: u8, balance: &BalanceConfig) -> (f32, f32) {
    let w = &balance.world;
    let pad = w.ring_margin + balance.pve.attractor.radius;
    match ring {
        0 => (w.spawn_min_radius, (w.ring1_radius - pad).max(w.spawn_min_radius)),
        1 => (w.ring1_radius + pad, (w.ring2_radius - pad).max(w.ring1_radius + pad)),
        _ => (w.ring2_radius + pad, (w.map_radius - pad).max(w.ring2_radius + pad)),
    }
}

/// Выбирает индекс кольца `0..=2` пропорционально ненулевым целым весам `weights`.
fn pick_weighted_ring(weights: [usize; 3], mut seed: u64) -> u8 {
    let total: usize = weights.iter().sum();
    let mut roll = (next_u64(&mut seed) as usize) % total.max(1);
    for (idx, &w) in weights.iter().enumerate() {
        if w == 0 {
            continue;
        }
        if roll < w {
            return idx as u8;
        }
        roll -= w;
    }
    0
}

/// Один шаг детерминированного генератора `splitmix64` (без `SystemTime` и внешних крейтов).
fn next_u64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Возвращает псевдослучайное число с плавающей точкой в полуинтервале `[0.0, 1.0)`.
fn next_f32_01(state: &mut u64) -> f32 {
    // Берём старшие 24 бита — ровно столько помещается в мантиссу `f32` без потери точности.
    ((next_u64(state) >> 40) as f32) / ((1u32 << 24) as f32)
}
