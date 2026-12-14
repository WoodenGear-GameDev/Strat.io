//! Гравитация масс 3-кольцевой арены и границы колец (`docs/architecture.md` §4, §7).
//! Базы с Ядром Lv2 и Lv3 физически выталкиваются во 2-е и 3-е кольца соответственно.

use crate::config::BalanceConfig;

/// Возвращает физический радиус диска зоны Ядра (`95` для Lv1, `145` для Lv2+).
pub fn zone_radius(hq_level: u8, balance: &BalanceConfig) -> f32 {
    if hq_level >= 2 {
        balance.world.zone_lv2_radius
    } else {
        balance.world.zone_base_radius
    }
}

/// Возвращает минимальный радиус целевого кольца базы по уровню Ядра (без запаса `ring_margin`).
pub fn min_ring_border(hq_level: u8, balance: &BalanceConfig) -> f32 {
    match hq_level {
        1 => 0.0,
        2 => balance.world.ring1_radius,
        _ => balance.world.ring2_radius,
    }
}

/// Возвращает равновесный радиус `r_eq` кольца (`1025 / 2675 / 3900` при стандартном конфиге).
pub fn equilibrium_radius(hq_level: u8, balance: &BalanceConfig) -> f32 {
    let w = &balance.world;
    match hq_level {
        1 => w.ring1_radius * 0.5,
        2 => (w.ring1_radius + w.ring2_radius) * 0.5,
        _ => (w.ring2_radius + w.map_radius) * 0.5,
    }
}

/// Выталкивает базу с Ядром Lv2/Lv3 из внутренних колец в её целевое кольцо (`step_mass_gravity`)
/// и удерживает её внутри границ арены.
pub fn step_mass_gravity(
    x: &mut f32,
    y: &mut f32,
    hq_level: u8,
    dt_sec: f32,
    balance: &BalanceConfig,
) {
    if dt_sec <= 0.0 {
        return;
    }

    let r = x.hypot(*y);
    let min_border = min_ring_border(hq_level, balance);
    let target_min_r = if min_border > 0.0 {
        min_border + balance.world.ring_margin
    } else {
        0.0
    };

    if r < target_min_r {
        let step = (balance.world.gravity_pull_strength * dt_sec)
            .min(balance.world.max_base_speed * dt_sec)
            .min(target_min_r - r);
        let (dir_x, dir_y) = if r > 1e-3 {
            (*x / r, *y / r)
        } else {
            (1.0, 0.0)
        };
        *x += dir_x * step;
        *y += dir_y * step;
    }

    // Не даём базе вылететь за внешний край арены.
    let max_r = (balance.world.map_radius - zone_radius(hq_level, balance)).max(1.0);
    let new_r = x.hypot(*y);
    if new_r > max_r {
        let scale = max_r / new_r;
        *x *= scale;
        *y *= scale;
    }
}
