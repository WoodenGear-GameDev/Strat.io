//! Периодическая адаптация типов дронов в Казармах PvP-бота (`SetBarracksMode`)
//! под профиль архетипа `arch.role.army_mix` и память разведки `mem.seen_bases`.

use crate::building;
use crate::command::GameCommand;
use crate::config::{BalanceConfig, BotArchetypeConfig};
use stratio_types::{DroneKind, SlotId};

use super::memory::BotMemory;
use super::perception::BotView;

/// Описание одной Казармы при распределении типов дронов.
struct BarracksEntry {
    slot: SlotId,
    level: u8,
    drone: DroneKind,
}

/// Раз в `barracks_adapt_interval_sec` (`6.0` с) проверяет Казармы (`Lv3 -> Lv1`)
/// и возвращает до одной команды `SetBarracksMode`, выравнивая состав армии под `adapted_army_mix`.
pub fn pick_action(
    view: &BotView<'_>,
    mem: &mut BotMemory,
    arch: &BotArchetypeConfig,
    balance: &BalanceConfig,
) -> Option<GameCommand> {
    if mem.barracks_adapt_timer_sec > 0.0 {
        return None;
    }
    mem.barracks_adapt_timer_sec = balance.ai.base_build.barracks_adapt_interval_sec;

    let mut barracks: Vec<BarracksEntry> = view
        .me
        .grid
        .buildings()
        .iter()
        .filter_map(|(&slot, b)| {
            let drone = b.barracks_drone()?;
            Some(BarracksEntry {
                slot,
                level: b.level,
                drone,
            })
        })
        .collect();
    if barracks.is_empty() {
        return None;
    }
    // Обходим Казармы от старшего уровня к младшему (`Lv3 -> Lv1`), чтобы дорогие Казармы Lv3
    // первыми закрывали квоту Титанов, а не переводились на Рейдеров/Стрелков.
    barracks.sort_by(|a, b| b.level.cmp(&a.level));

    let mut mix = adapted_army_mix(view, mem, arch);
    let mix_sum = (mix[0] + mix[1] + mix[2]).max(0.01);
    mix = [mix[0] / mix_sum, mix[1] / mix_sum, mix[2] / mix_sum];

    let total = barracks.len() as f32;
    let target_quotas = target_barracks_quotas(mix, barracks.len());
    let mut assigned = [0usize; 3];
    // Порядок от старшего класса к младшему: при открытой целой квоте Казарма берёт самый высокий доступный тир.
    let options = [
        (
            DroneKind::Titan,
            2usize,
            building::required_barracks_level(DroneKind::Titan),
        ),
        (
            DroneKind::Shooter,
            1usize,
            building::required_barracks_level(DroneKind::Shooter),
        ),
        (
            DroneKind::Raider,
            0usize,
            building::required_barracks_level(DroneKind::Raider),
        ),
    ];

    for entry in &barracks {
        let mut chosen: Option<(DroneKind, usize)> = None;
        for (kind, idx, min_lv) in options {
            if entry.level >= min_lv && assigned[idx] < target_quotas[idx] {
                chosen = Some((kind, idx));
                break;
            }
        }
        let (best_kind, chosen_idx) = chosen.unwrap_or_else(|| {
            let mut best = (DroneKind::Raider, 0usize);
            let mut best_deficit = f32::NEG_INFINITY;
            for (kind, idx, min_lv) in options {
                if entry.level < min_lv {
                    continue;
                }
                let deficit = mix[idx] - (assigned[idx] as f32 / total);
                if deficit > best_deficit {
                    best_deficit = deficit;
                    best = (kind, idx);
                }
            }
            best
        });
        assigned[chosen_idx] += 1;
        if best_kind != entry.drone {
            return Some(GameCommand::SetBarracksMode {
                slot: entry.slot,
                drone_kind: best_kind,
            });
        }
    }
    None
}

/// Сдвигает базовые доли `[Рейдер, Стрелок, Титан]` по памяти разведки (`mem.seen_bases`) и `view.visible_bases`.
fn adapted_army_mix(
    view: &BotView<'_>,
    mem: &BotMemory,
    arch: &BotArchetypeConfig,
) -> [f32; 3] {
    let mut mix = arch.role.army_mix;
    // Турели суммируем по памяти `seen_bases` (40 с), чтобы Казармы не мигали при уходе врага на край тумана.
    let seen_turrets: usize = mem.seen_bases.values().map(|s| s.turret_count).sum();
    let mut seen_engines = 0usize;
    let mut seen_modules = 0usize;
    for vb in &view.visible_bases {
        seen_engines += vb.visible_engine_count;
        seen_modules += vb.visible_module_count;
    }

    if seen_turrets >= 4 {
        mix[0] *= 0.5;
        mix[1] += 0.15;
        mix[2] += 0.15;
    } else if seen_modules >= 3 && seen_turrets <= 1 {
        mix[0] += 0.25;
    }
    if seen_engines >= 1 {
        mix[2] *= 0.5;
        mix[0] += 0.10;
        mix[1] += 0.15;
    }
    mix
}

/// Округляет нормализованные доли `[Рейдер, Стрелок, Титан]` в целые квоты казарм
/// методом наибольшего остатка (сумма квот всегда равна `total`).
fn target_barracks_quotas(mix: [f32; 3], total: usize) -> [usize; 3] {
    let mut quotas = [0usize; 3];
    let mut remainders = [0.0_f32; 3];
    let mut used = 0usize;
    for i in 0..3 {
        let exact = mix[i] * (total as f32);
        let base = exact.floor() as usize;
        quotas[i] = base;
        remainders[i] = exact - (base as f32);
        used += base;
    }
    // Оставшиеся слоты отдаём типам с наибольшим дробным остатком.
    while used < total {
        let mut best_idx = 0usize;
        let mut best_rem = -1.0_f32;
        for (i, &rem) in remainders.iter().enumerate() {
            if rem > best_rem {
                best_rem = rem;
                best_idx = i;
            }
        }
        quotas[best_idx] += 1;
        remainders[best_idx] = -1.0;
        used += 1;
    }
    quotas
}
