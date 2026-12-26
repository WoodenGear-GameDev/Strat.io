//! Переключение режимов Турелей `Lv2+` PvP-бота (`Autocannon` / `Plasma` / `Siege`).
//! Работает строго поверх `&BotView` и `&EnergyBudget` (без доступа к `&WorldState`), с кулдауном `turret_mode_cooldown_sec`.

use crate::arena;
use crate::building;
use crate::command::GameCommand;
use crate::config::{BalanceConfig, BotArchetypeConfig};
use crate::grid;
use stratio_types::{SlotId, TurretMode};

use super::budget::EnergyBudget;
use super::memory::BotMemory;
use super::perception::BotView;
use super::target_select;

/// Описание одной Турели с открытыми режимами для сортировки от внешних к внутренним.
struct TurretEntry {
    slot: SlotId,
    level: u8,
    mode: TurretMode,
    dist_from_hq: f32,
}

/// Выбирает до одной команды `SetTurretMode` (внешние Турели первыми,
/// возврат в `Autocannon` при энергоголоде, без перекидывания `Siege <-> Plasma`, пока есть `Autocannon`).
pub fn pick_action(
    view: &BotView<'_>,
    mem: &mut BotMemory,
    budget: &EnergyBudget,
    arch: &BotArchetypeConfig,
    balance: &BalanceConfig,
) -> Option<GameCommand> {
    let base = view.me;
    let tac = &balance.ai.turrets;
    let plasma_min_lv = building::required_turret_level(TurretMode::Plasma);
    let siege_min_lv = building::required_turret_level(TurretMode::Siege);
    let in_combat = base.combat.last_attacked_sec < tac.turret_combat_window_sec;
    let low_energy = in_combat && base.economy.energy() < budget.cap * tac.turret_low_energy_ratio;

    let scan_r = arena::zone_radius(base.grid.hq_level(), balance) + tac.turret_scan_extra_px;
    let mut enemy_swarm = 0usize;
    for d in &view.enemy_drones {
        if (d.pos.x - base.x).hypot(d.pos.y - base.y) <= scan_r {
            enemy_swarm += 1;
        }
    }

    let mut turrets: Vec<TurretEntry> = base
        .grid
        .buildings()
        .iter()
        .filter_map(|(&slot, b)| {
            let mode = b.turret_mode()?;
            // Смена режима Турели в Stratio мгновенная (`0` с), поэтому повреждённые турели тоже можно переключать.
            if b.level < plasma_min_lv {
                return None;
            }
            let (lx, ly) = grid::axial_to_pixel(slot.coord(), balance.world.hex_size);
            Some(TurretEntry {
                slot,
                level: b.level,
                mode,
                dist_from_hq: lx.hypot(ly),
            })
        })
        .collect();
    if turrets.is_empty() {
        // Даже если турелей Lv2+ ещё нет, турели Lv1 всё равно умеют фокусить приоритетный модуль врага.
        return target_select::pick_turret_focus(view, mem, enemy_swarm, balance);
    }
    // Внешние Турели (дальше от Ядра) настраиваются первыми, чтобы `Siege` стоял на переднем крае.
    turrets.sort_by(|a, b| b.dist_from_hq.total_cmp(&a.dist_from_hq));

    if low_energy {
        if let Some(t) = turrets.iter().find(|t| t.mode != TurretMode::Autocannon) {
            return Some(GameCommand::SetTurretMode {
                slot: t.slot,
                mode: TurretMode::Autocannon,
            });
        }
        return target_select::pick_turret_focus(view, mem, enemy_swarm, balance);
    }

    let base_scan_r = scan_r + 120.0;
    let enemy_base_visible = view.visible_bases.iter().any(|vb| {
        !vb.has_shield && (vb.pos.x - base.x).hypot(vb.pos.y - base.y) <= base_scan_r
    });
    let enemy_base_remembered = mem.seen_bases.values().any(|seen| {
        !seen.has_shield
            && seen.age_sec <= tac.recent_enemy_base_memory_sec
            && (seen.pos.x - base.x).hypot(seen.pos.y - base.y) <= base_scan_r
    });
    let enemy_base_near = enemy_base_visible || enemy_base_remembered;
    let active_attractor_near = view.attractors.iter().any(|a| {
        a.is_active && (a.pos.x - base.x).hypot(a.pos.y - base.y) <= base_scan_r
    });
    // Бонус `2.10x` Осадной работает только по статическим целям (здания и Аттракторы);
    // по Титанам Пулемёт Lv3 бьёт сильнее и дешевле, поэтому Титаны не включают Siege.
    let siege_target_near = enemy_base_near || active_attractor_near;

    let total = turrets.len();
    let siege_capable = turrets.iter().filter(|t| t.level >= siege_min_lv).count();
    let cur_plasma = turrets.iter().filter(|t| t.mode == TurretMode::Plasma).count();
    let cur_siege = turrets.iter().filter(|t| t.mode == TurretMode::Siege).count();
    let has_auto = turrets.iter().any(|t| t.mode == TurretMode::Autocannon);

    let desired_siege = if siege_capable == 0 {
        0
    } else if siege_target_near {
        ((siege_capable as f32) * tac.turret_siege_share).ceil() as usize
    } else {
        siege_capable / 3
    };
    let non_siege = total.saturating_sub(desired_siege);
    let pres = arch.character.preservation;
    let idle_r = tac.turret_plasma_idle_range;
    let swarm_r = tac.turret_plasma_swarm_range;
    // В дуэли по базе или Аттрактору без роя переводим не-осадные турели в `Autocannon` ради максимального DPS по статике;
    // в мирное время держим дежурную долю `Plasma` по `preservation`, а при рое поднимаем до боевого диапазона.
    let desired_plasma = if siege_target_near && enemy_swarm == 0 {
        0
    } else if enemy_swarm >= tac.turret_plasma_swarm_min {
        let share = swarm_r[0] + (swarm_r[1] - swarm_r[0]) * pres;
        ((non_siege as f32) * share).ceil() as usize
    } else if non_siege >= 2 {
        let share = idle_r[0] + (idle_r[1] - idle_r[0]) * pres;
        ((non_siege as f32) * share).round().max(1.0) as usize
    } else {
        0
    };

    if cur_siege < desired_siege
        && let Some(t) = turrets.iter().find(|t| {
            t.level >= siege_min_lv
                && t.mode != TurretMode::Siege
                && (!has_auto || t.mode == TurretMode::Autocannon)
        })
    {
        return Some(GameCommand::SetTurretMode {
            slot: t.slot,
            mode: TurretMode::Siege,
        });
    }
    if cur_plasma < desired_plasma
        && let Some(t) = turrets
            .iter()
            .find(|t| t.mode != TurretMode::Plasma && (!has_auto || t.mode == TurretMode::Autocannon))
    {
        return Some(GameCommand::SetTurretMode {
            slot: t.slot,
            mode: TurretMode::Plasma,
        });
    }
    if cur_plasma > desired_plasma
        && enemy_swarm == 0
        && let Some(t) = turrets.iter().find(|t| t.mode == TurretMode::Plasma)
    {
        return Some(GameCommand::SetTurretMode {
            slot: t.slot,
            mode: TurretMode::Autocannon,
        });
    }
    if cur_siege > desired_siege
        && !siege_target_near
        && let Some(t) = turrets.iter().find(|t| t.mode == TurretMode::Siege)
    {
        return Some(GameCommand::SetTurretMode {
            slot: t.slot,
            mode: TurretMode::Autocannon,
        });
    }

    // Если режимы турелей уже настроены — подбираем или сбрасываем фокус на приоритетный модуль врага.
    target_select::pick_turret_focus(view, mem, enemy_swarm, balance)
}
