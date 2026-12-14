//! Спавн новых баз в Кольце 1 по спирали подсолнуха (модель Фогеля) и стартовая сборка аванпоста Улья.
//! Опирается на docs/architecture.md §7 и §9:
//! - при старте комнаты предвычисляется `N` якорных точек в `[R_min, R_max]` с золотым углом `φ ≈ 137.508°`;
//! - для нового игрока выбирается одна из Топ-3 самых удалённых от живых баз точек + лёгкий сдвиг;
//! - общие функции выбора слотов Улья (`pick_outer_turret_slot`, `pick_random_full_slot`, `pick_random_generator_slot`)
//!   переиспользуются при бесплатном спавне Улья и при его платной достройке в `ai/hive.rs`.

use crate::building::{self, BaseGrid, BuildingKind, SlotId};
use crate::config::BalanceConfig;
use crate::drone::DroneKind;
use crate::economy::EconomyState;
use crate::grid::{self, ALL_RHOMBUSES};

/// Золотой угол в радианах: `π * (3 - √5) ≈ 2.3999632` рад (`≈ 137.508°`).
/// Даёт максимально равномерное заполнение круга без лучей и скоплений.
const GOLDEN_ANGLE_RAD: f32 = 2.399_963_2;

/// Одна предвычисленная якорная точка спавна на арене.
#[derive(Clone, Copy)]
pub struct SpawnPoint {
    pub x: f32,
    pub y: f32,
}

/// Генерирует `count` равномерно распределённых якорных точек в кольце `[r_min, r_max]`
/// по формуле Фогеля: `θ_k = k * φ`, `r_k = sqrt(r_min² + (r_max² - r_min²) * (k + 0.5) / N)`.
pub fn generate_sunflower_points(count: usize, r_min: f32, r_max: f32) -> Vec<SpawnPoint> {
    let mut points = Vec::with_capacity(count);
    if count == 0 {
        return points;
    }

    let r_min_sq = r_min * r_min;
    let r_span_sq = (r_max * r_max - r_min_sq).max(0.0);
    let total = count as f32;

    for k in 0..count {
        let theta = (k as f32) * GOLDEN_ANGLE_RAD;
        let frac = (k as f32 + 0.5) / total;
        let radius = (r_min_sq + r_span_sq * frac).sqrt();
        points.push(SpawnPoint {
            x: radius * theta.cos(),
            y: radius * theta.sin(),
        });
    }

    points
}

/// Выбирает точку спавна из Топ-3 самых свободных якорных точек (по максимальному минимальному
/// расстоянию до всех существующих баз) и добавляет лёгкий сдвиг `jitter` (1–1.5 гекса).
///
/// Параметр `seed` задаёт детерминированный выбор без системного времени и `rand` в `stratio-core`.
pub fn pick_spawn_point(
    anchors: &[SpawnPoint],
    existing_centers: &[(f32, f32)],
    hex_size: f32,
    seed: u64,
) -> (f32, f32) {
    if anchors.is_empty() {
        return (0.0, 0.0);
    }

    // Считаем для каждой якорной точки квадрат расстояния до ближайшей существующей базы.
    let mut scored: Vec<(SpawnPoint, f32)> = Vec::with_capacity(anchors.len());
    for &anchor in anchors {
        let min_dist_sq = nearest_dist_sq(anchor, existing_centers);
        scored.push((anchor, min_dist_sq));
    }

    // Сортируем по убыванию: в начале списка оказываются самые свободные точки.
    scored.sort_by(|a, b| b.1.total_cmp(&a.1));

    let top_count = scored.len().min(3);
    let chosen = scored[(seed as usize) % top_count].0;

    // Лёгкий сдвиг ~1.2 гекса по детерминированному углу (ограничиваем `seed % 1024`,
    // чтобы при касте в `f32` не терять точность фазы `cos`/`sin` на больших `u64`).
    let jitter_angle = ((seed % 1024) as f32) * GOLDEN_ANGLE_RAD;
    let jitter_dist = hex_size * 1.2;
    (
        chosen.x + jitter_dist * jitter_angle.cos(),
        chosen.y + jitter_dist * jitter_angle.sin(),
    )
}

/// Возвращает квадрат расстояния от точки `p` до ближайшего центра из `existing_centers`
/// (или `f32::MAX`, если на арене ещё нет ни одной базы).
fn nearest_dist_sq(p: SpawnPoint, existing_centers: &[(f32, f32)]) -> f32 {
    let mut best = f32::MAX;
    for &(bx, by) in existing_centers {
        let dx = p.x - bx;
        let dy = p.y - by;
        let dist_sq = dx * dx + dy * dy;
        if dist_sq < best {
            best = dist_sq;
        }
    }
    best
}

/// Бесплатно собирает стартовый аванпост Улья: `target_barracks` Казарм Lv2 (2 Рейдера + 1 Стрелок),
/// `target_generators` Генераторов Lv2 в случайных ромбах и `target_turrets` Турелей Lv1 на внешнем периметре.
pub(crate) fn seed_hive_outpost(
    grid: &mut BaseGrid,
    temp_economy: &mut EconomyState,
    balance: &BalanceConfig,
    seed: &mut u64,
) {
    let hive = &balance.pve.hive;

    // 1. Сначала ставим Казармы Lv2 в случайные свободные гексы (вторая на Стрелков, остальные на Рейдеров).
    for i in 0..hive.target_barracks {
        let Some(slot) = pick_random_full_slot(grid, BuildingKind::Barracks, seed) else {
            break;
        };
        if building::build(grid, temp_economy, slot, BuildingKind::Barracks, balance).is_ok() {
            let _ = building::upgrade(grid, temp_economy, slot, balance);
            let drone_kind = if i == 1 {
                DroneKind::Shooter
            } else {
                DroneKind::Raider
            };
            let _ = building::set_barracks_mode(grid, slot, false, drone_kind, balance);
        }
    }

    // 2. Ставим Генераторы Lv2 в случайные свободные ромбы (примыкающие к Ядру/Казармам).
    for _ in 0..hive.target_generators {
        let Some(slot) = pick_random_generator_slot(grid, seed) else {
            break;
        };
        if building::build(grid, temp_economy, slot, BuildingKind::Generator, balance).is_ok() {
            let _ = building::upgrade(grid, temp_economy, slot, balance);
        }
    }

    // 3. Турели Lv1 ставим последними: к этому моменту открыт внешний пояс,
    // поэтому они ложатся на внешний край базы и разносятся подальше друг от друга.
    for _ in 0..hive.target_turrets {
        let Some(slot) = pick_outer_turret_slot(grid, balance.world.hex_size) else {
            break;
        };
        let _ = building::build(grid, temp_economy, slot, BuildingKind::Turret, balance);
    }
}

/// Выбирает случайный валидный целый гекс (`can_place`) для постройки модуля `kind`.
pub(crate) fn pick_random_full_slot(
    grid: &BaseGrid,
    kind: BuildingKind,
    seed: &mut u64,
) -> Option<SlotId> {
    let mut candidates: Vec<SlotId> = grid
        .open_hexes()
        .iter()
        .map(|&c| SlotId::Full(c))
        .filter(|&slot| building::can_place(grid, slot, kind))
        .collect();
    if candidates.is_empty() {
        return None;
    }
    candidates.sort_by_key(|s| (s.coord().q, s.coord().r));
    let idx = (next_u64(seed) as usize) % candidates.len();
    Some(candidates[idx])
}

/// Выбирает случайный валидный ромб (`can_place`) для постройки Генератора.
pub(crate) fn pick_random_generator_slot(grid: &BaseGrid, seed: &mut u64) -> Option<SlotId> {
    let mut candidates: Vec<SlotId> = Vec::new();
    for &coord in grid.open_hexes() {
        for rh in ALL_RHOMBUSES {
            let slot = SlotId::Rhombus(coord, rh);
            if building::can_place(grid, slot, BuildingKind::Generator) {
                candidates.push(slot);
            }
        }
    }
    if candidates.is_empty() {
        return None;
    }
    candidates.sort_by_key(|s| match *s {
        SlotId::Rhombus(c, r) => (c.q, c.r, r as u8),
        SlotId::Full(c) => (c.q, c.r, 255),
    });
    let idx = (next_u64(seed) as usize) % candidates.len();
    Some(candidates[idx])
}

/// Выбирает валидный гекс для Турели Улья на внешнем краю базы,
/// одновременно максимально удалённый от Ядра и разнесённый подальше от уже стоящих Турелей.
pub(crate) fn pick_outer_turret_slot(grid: &BaseGrid, hex_size: f32) -> Option<SlotId> {
    let existing_turrets: Vec<(f32, f32)> = grid
        .buildings()
        .iter()
        .filter(|(_, b)| b.kind == BuildingKind::Turret)
        .map(|(&slot, _)| grid::axial_to_pixel(slot.coord(), hex_size))
        .collect();

    let mut best_slot: Option<SlotId> = None;
    let mut best_score = f32::NEG_INFINITY;

    for &coord in grid.open_hexes() {
        let slot = SlotId::Full(coord);
        if !building::can_place(grid, slot, BuildingKind::Turret) {
            continue;
        }
        let (x, y) = grid::axial_to_pixel(coord, hex_size);
        let dist_hq = x.hypot(y);
        let min_turret_dist = if existing_turrets.is_empty() {
            0.0
        } else {
            existing_turrets
                .iter()
                .map(|&(tx, ty)| (x - tx).hypot(y - ty))
                .fold(f32::INFINITY, f32::min)
        };
        let score = dist_hq + min_turret_dist;
        if score > best_score {
            best_score = score;
            best_slot = Some(slot);
        }
    }
    best_slot
}

/// Детерминированный шаг `splitmix64` (без зависимости от системного времени ОС).
pub(crate) fn next_u64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// Возвращает псевдослучайное число в диапазоне `[0.0, 1.0)`.
pub(crate) fn next_unit_f32(state: &mut u64) -> f32 {
    ((next_u64(state) >> 40) as f32) / ((1u32 << 24) as f32)
}
