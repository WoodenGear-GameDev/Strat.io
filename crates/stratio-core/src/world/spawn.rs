//! Спавн новых баз в Кольце 1 по спирали подсолнуха (модель Фогеля).
//! Опирается на docs/architecture.md §7:
//! - при старте комнаты предвычисляется `N` якорных точек в `[R_min, R_max]` с золотым углом `φ ≈ 137.508°`;
//! - для нового игрока выбирается одна из Топ-3 самых удалённых от живых баз точек + лёгкий сдвиг.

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
