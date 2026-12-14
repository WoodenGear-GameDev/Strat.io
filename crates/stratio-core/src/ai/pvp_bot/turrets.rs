//! Переключение режимов Турелей `Lv2+` PvP-бота (`Autocannon` / `Plasma` / `Siege`).
//! Работает строго поверх `&BotView` и `&EnergyBudget` (без доступа к `&WorldState`), с кулдауном `2.0` с.

use crate::arena;
use crate::command::GameCommand;
use crate::config::{BalanceConfig, BotArchetypeConfig};
use crate::grid;
use crate::types::{DroneKind, SlotId, TurretMode};

use super::memory::EnergyBudget;
use super::perception::BotView;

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
    budget: &EnergyBudget,
    arch: &BotArchetypeConfig,
    balance: &BalanceConfig,
) -> Option<GameCommand> {
    let base = view.me;
    let plasma_min_lv = balance.combat.turret_mode(TurretMode::Plasma).min_level;
    let siege_min_lv = balance.combat.turret_mode(TurretMode::Siege).min_level;
    let in_combat = base.combat.last_attacked_sec < 4.0;
    let low_energy = in_combat
        && base.economy.energy() < budget.cap * balance.ai.tactics.turret_low_energy_ratio;

    let mut turrets: Vec<TurretEntry> = base
        .grid
        .buildings()
        .iter()
        .filter_map(|(&slot, b)| {
            let mode = b.turret_mode()?;
            if b.level < plasma_min_lv
                || (in_combat && b.hp < b.max_hp * balance.ai.tactics.turret_combat_reconfig_hp)
            {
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
        return None;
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
        return None;
    }

    let scan_r = arena::zone_radius(base.grid.hq_level(), balance) + 420.0;
    let mut enemy_swarm = 0usize;
    let mut enemy_titans = 0usize;
    for d in &view.enemy_drones {
        if (d.pos.x - base.x).hypot(d.pos.y - base.y) <= scan_r {
            enemy_swarm += 1;
            if d.kind == DroneKind::Titan {
                enemy_titans += 1;
            }
        }
    }
    let enemy_base_near = view.visible_bases.iter().any(|vb| {
        !vb.has_shield && (vb.pos.x - base.x).hypot(vb.pos.y - base.y) <= scan_r + 120.0
    });

    let total = turrets.len();
    let siege_capable = turrets.iter().filter(|t| t.level >= siege_min_lv).count();
    let cur_plasma = turrets.iter().filter(|t| t.mode == TurretMode::Plasma).count();
    let cur_siege = turrets.iter().filter(|t| t.mode == TurretMode::Siege).count();
    let has_auto = turrets.iter().any(|t| t.mode == TurretMode::Autocannon);

    let desired_siege = if siege_capable == 0 {
        0
    } else if arch.role.turret_share >= 0.70 || enemy_base_near || enemy_titans > 0 {
        ((siege_capable as f32) * 0.65).ceil() as usize
    } else {
        siege_capable / 3
    };
    let desired_plasma = if enemy_swarm >= 6 {
        ((total.saturating_sub(desired_siege)) as f32 * 0.60).ceil() as usize
    } else if enemy_swarm >= 3 {
        1.min(total.saturating_sub(desired_siege))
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
    None
}
