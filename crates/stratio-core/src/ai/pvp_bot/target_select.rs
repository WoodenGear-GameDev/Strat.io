//! Выбор конкретного вражеского модуля под снос отдельно для отряда дронов и для турелей базы.
//! Использует единую сортировку `(ранг_с_бонусом_BFS, остаток_HP, дистанция)` и честный 1-шаговый BFS
//! строго по `vb.visible_modules` с кэшированием в `SeenBase` (пересчёт только при смене числа модулей).

use std::collections::{BTreeSet, VecDeque};

use crate::arena;
use crate::building;
use crate::command::GameCommand;
use crate::config::{BalanceConfig, BotArchetypeConfig};
use crate::grid::ALL_RHOMBUSES;
use crate::world::BaseMotion;
use stratio_types::{
    AxialCoord, BuildingKind, DroneKind, OrderTarget, Rhombus, SlotId, StaticTargetRef, TargetSlot,
};

use super::memory::BotMemory;
use super::perception::{BotView, Point, SeenBase, VisibleBase};

/// Противоположный ромб соседнего гекса для каждого из 6 рёбер `building::HEX_EDGE_OFFSETS`.
/// Совпадает с `building/placement.rs`: `Sector0` (0, 1), `Sector1` (2, 3), `Sector2` (4, 5).
const OPPOSITE_RHOMBUSES: [Rhombus; 6] = [
    Rhombus::Sector1,
    Rhombus::Sector2,
    Rhombus::Sector2,
    Rhombus::Sector0,
    Rhombus::Sector0,
    Rhombus::Sector1,
];

/// Кандидат на фокус с итоговым рангом, остатком HP и дистанцией.
struct ModuleCandidate {
    slot: SlotId,
    rank: i16,
    hp_ratio: f32,
    dist: f32,
}

/// Выбирает приоритетный видимый модуль базы `vb` для отряда дронов (`SquadOrder(Focus)`):
/// 1) добивание Ядра `< hq_finish_focus_hp`;
/// 2) сортировка `(базовый_ранг - бонус_BFS, hp_ratio, дистанция_до_origin)`.
pub fn pick_drone_target(
    vb: &VisibleBase,
    origin: Point,
    view: &BotView<'_>,
    mem: &mut BotMemory,
    arch: &BotArchetypeConfig,
    balance: &BalanceConfig,
) -> Option<SlotId> {
    let ts_cfg = &balance.ai.target_select;
    let finish_hp = ts_cfg.hq_finish_focus_hp;
    if let Some(hq) = vb
        .visible_modules
        .iter()
        .find(|m| m.kind == BuildingKind::Hq && m.hp_ratio < finish_hp)
    {
        return Some(hq.slot);
    }

    let gains = ensure_cascade_cache(vb, mem, balance);
    let raiders = view
        .my_drones
        .iter()
        .filter(|d| d.kind == DroneKind::Raider)
        .count();
    let raiders_majority = !view.my_drones.is_empty() && raiders * 2 > view.my_drones.len();
    let ranks = if arch.role.prefer_node_snipe {
        if raiders_majority {
            &ts_cfg.sniper_raider_ranks
        } else {
            &ts_cfg.sniper_ranks
        }
    } else if raiders_majority {
        &ts_cfg.drone_raider_ranks
    } else {
        &ts_cfg.drone_ranks
    };
    let hex_size = balance.world.hex_size;

    vb.visible_modules
        .iter()
        .map(|m| {
            let base_rank = ranks.for_kind(m.kind);
            let bonus = cascade_bonus_for_slot(&gains, m.slot, ts_cfg.max_cascade_rank_bonus);
            let (mx, my) = module_approx_pos(vb, m.slot, hex_size);
            ModuleCandidate {
                slot: m.slot,
                rank: base_rank - bonus,
                hp_ratio: m.hp_ratio,
                dist: (mx - origin.x).hypot(my - origin.y),
            }
        })
        .min_by(compare_candidates)
        .map(|c| c.slot)
}

/// Выбирает или сбрасывает фокус турелей базы (`GameCommand::BaseOrder`):
/// - не мешает движению/побегу (работает только когда `mem.move_goal.is_none()`);
/// - при рое вражеских дронов (`enemy_swarm >= turret_plasma_swarm_min`) снимает фокус со здания,
///   чтобы `Plasma`-турели свободно чистили рой авто-таргетингом;
/// - иначе фокусит лучший видимый модуль в пределах дальности турелей (`Турель -> Движок -> Узел -> Казарма`).
pub fn pick_turret_focus(
    view: &BotView<'_>,
    mem: &mut BotMemory,
    enemy_swarm: usize,
    balance: &BalanceConfig,
) -> Option<GameCommand> {
    if mem.move_goal.is_some() {
        return None;
    }

    let base = view.me;
    let ts_cfg = &balance.ai.target_select;
    let cur_building_focus = match base.motion {
        BaseMotion::Order {
            target: OrderTarget::Focus(StaticTargetRef::Building(ts)),
            ..
        } => Some(ts),
        _ => None,
    };

    // В рое дронов отпускаем фокус на здание, чтобы Plasma могла бить по рою.
    if enemy_swarm >= balance.ai.turrets.turret_plasma_swarm_min {
        return cur_building_focus.map(|_| GameCommand::BaseOrder(None));
    }

    let max_turret_range = base
        .grid
        .buildings()
        .values()
        .filter_map(|b| {
            let mode = b.turret_mode()?;
            Some(balance.combat.turret_level_stats(mode, b.level).range)
        })
        .fold(0.0_f32, f32::max);
    if max_turret_range <= 0.0 {
        return None;
    }

    let reach = base.grid.welzl().radius + max_turret_range;
    let hex_size = balance.world.hex_size;
    let finish_hp = ts_cfg.hq_finish_focus_hp;

    let mut best_target: Option<(u32, ModuleCandidate)> = None;
    for vb in &view.visible_bases {
        if vb.has_shield || vb.visible_modules.is_empty() {
            continue;
        }
        // Быстрый отсев заведомо далёких баз до расчёта BFS и перебора модулей.
        let center_dist = (vb.pos.x - base.x).hypot(vb.pos.y - base.y);
        if center_dist > reach + vb.zone_radius + hex_size * 3.0 {
            continue;
        }

        let gains = ensure_cascade_cache(vb, mem, balance);
        for m in &vb.visible_modules {
            let (mx, my) = module_approx_pos(vb, m.slot, hex_size);
            let dist = (mx - base.x).hypot(my - base.y);
            if dist > reach {
                continue;
            }
            let rank = if m.kind == BuildingKind::Hq && m.hp_ratio < finish_hp {
                -10
            } else {
                ts_cfg.turret_ranks.for_kind(m.kind)
                    - cascade_bonus_for_slot(&gains, m.slot, ts_cfg.max_cascade_rank_bonus)
            };
            let cand = ModuleCandidate {
                slot: m.slot,
                rank,
                hp_ratio: m.hp_ratio,
                dist,
            };
            if best_target
                .as_ref()
                .is_none_or(|(_, prev)| compare_candidates(&cand, prev).is_lt())
            {
                best_target = Some((vb.id, cand));
            }
        }
    }

    let Some((owner_id, best)) = best_target else {
        return None;
    };
    let desired = TargetSlot {
        owner_id,
        slot: best.slot,
    };
    if cur_building_focus == Some(desired) {
        return None;
    }
    Some(GameCommand::BaseOrder(Some(OrderTarget::Focus(
        StaticTargetRef::Building(desired),
    ))))
}

/// Обновляет и возвращает кэшированный список `(SlotId, cascade_gain)` для базы `vb`.
/// Пересчитывает 1-шаговый BFS только когда изменилось число видимых модулей (очередной снос/открытие).
fn ensure_cascade_cache(
    vb: &VisibleBase,
    mem: &mut BotMemory,
    balance: &BalanceConfig,
) -> Vec<(SlotId, u8)> {
    if !vb.center_visible || vb.visible_modules.len() < 4 {
        return Vec::new();
    }
    let Some(seen) = mem.seen_bases.get_mut(&vb.id) else {
        return Vec::new();
    };
    let vis_count = vb.visible_modules.len();
    if seen.cascade_visible_count == vis_count {
        return seen.cascade_gains.clone();
    }
    update_seen_cascade(vb, seen, balance);
    seen.cascade_gains.clone()
}

/// Честный 1-шаговый BFS по видимым модулям врага (повторяет правило `building/destruction.rs`,
/// включая точные общие рёбра ромбов и повторный проход при вторичной потере Узла).
fn update_seen_cascade(vb: &VisibleBase, seen: &mut SeenBase, balance: &BalanceConfig) {
    let hq_lv = vb.hq_level.unwrap_or(seen.hq_level);
    let hq_slot = SlotId::Full(AxialCoord { q: 0, r: 0 });
    let all_slots: BTreeSet<SlotId> = vb.visible_modules.iter().map(|m| m.slot).collect();
    if !all_slots.contains(&hq_slot) {
        seen.cascade_visible_count = vb.visible_modules.len();
        seen.cascade_gains.clear();
        return;
    }

    let all_node_slots: BTreeSet<SlotId> = vb
        .visible_modules
        .iter()
        .filter(|m| m.kind == BuildingKind::Node)
        .map(|m| m.slot)
        .collect();
    let base_nodes: Vec<AxialCoord> = all_node_slots.iter().map(|s| s.coord()).collect();
    let full_open = building::compute_open_hexes(hq_lv, &base_nodes, balance);

    let mut gains = Vec::new();
    for m in &vb.visible_modules {
        if m.kind == BuildingKind::Hq {
            continue;
        }

        let mut alive = all_slots.clone();
        alive.remove(&m.slot);

        // Если сносим сам Узел — сразу сужаем `open_hexes`, иначе стартуем с `full_open`.
        let mut narrowed_open: Option<BTreeSet<AxialCoord>> = if m.kind == BuildingKind::Node {
            let rem_nodes: Vec<AxialCoord> = all_node_slots
                .iter()
                .filter(|&&s| s != m.slot)
                .map(|s| s.coord())
                .collect();
            Some(building::compute_open_hexes(hq_lv, &rem_nodes, balance))
        } else {
            None
        };

        // Повторяем BFS, если обрушение задело Узел и дополнительно сжало `open_hexes`.
        loop {
            let open_hexes = narrowed_open.as_ref().unwrap_or(&full_open);
            let reachable = find_reachable_visible(&alive, open_hexes);
            if reachable.len() == alive.len() {
                break;
            }
            let lost_node = alive
                .difference(&reachable)
                .any(|slot| all_node_slots.contains(slot));
            alive = reachable;
            if !lost_node {
                break;
            }
            let rem_nodes: Vec<AxialCoord> = all_node_slots
                .iter()
                .filter(|slot| alive.contains(slot))
                .map(|s| s.coord())
                .collect();
            narrowed_open = Some(building::compute_open_hexes(hq_lv, &rem_nodes, balance));
        }

        let remaining_other = vb.visible_modules.len().saturating_sub(1);
        let collapsed = remaining_other.saturating_sub(alive.len());
        if collapsed >= 1 {
            gains.push((m.slot, collapsed.min(u8::MAX as usize) as u8));
        }
    }

    seen.cascade_visible_count = vb.visible_modules.len();
    seen.cascade_gains = gains;
}

/// Возвращает множество видимых слотов из `active_slots`, достижимых от Ядра `(0, 0)` внутри `open_hexes`.
fn find_reachable_visible(
    active_slots: &BTreeSet<SlotId>,
    open_hexes: &BTreeSet<AxialCoord>,
) -> BTreeSet<SlotId> {
    let hq_slot = SlotId::Full(AxialCoord { q: 0, r: 0 });
    let mut visited = BTreeSet::new();
    let mut queue = VecDeque::new();
    visited.insert(hq_slot);
    queue.push_back(hq_slot);

    while let Some(cur) = queue.pop_front() {
        for neighbor in adjacent_visible_slots(active_slots, cur) {
            if !open_hexes.contains(&neighbor.coord()) {
                continue;
            }
            if visited.insert(neighbor) {
                queue.push_back(neighbor);
            }
        }
    }
    visited
}

/// Возвращает все слоты из `active_slots`, касающиеся `slot` по общему ребру (как `building/placement.rs`).
fn adjacent_visible_slots(active_slots: &BTreeSet<SlotId>, slot: SlotId) -> Vec<SlotId> {
    let mut neighbors = Vec::new();
    match slot {
        SlotId::Full(coord) => {
            for edge_idx in 0..6 {
                push_edge_neighbors(active_slots, coord, edge_idx, &mut neighbors);
            }
        }
        SlotId::Rhombus(coord, rhombus) => {
            for &other in &ALL_RHOMBUSES {
                if other != rhombus {
                    let inner_slot = SlotId::Rhombus(coord, other);
                    if active_slots.contains(&inner_slot) {
                        neighbors.push(inner_slot);
                    }
                }
            }
            let first_edge = (rhombus as usize) * 2;
            push_edge_neighbors(active_slots, coord, first_edge, &mut neighbors);
            push_edge_neighbors(active_slots, coord, first_edge + 1, &mut neighbors);
        }
    }
    neighbors
}

/// Добавляет в `out` видимого соседа за ребром `edge_idx` гекса `coord` (целый гекс или прилегающий ромб).
fn push_edge_neighbors(
    active_slots: &BTreeSet<SlotId>,
    coord: AxialCoord,
    edge_idx: usize,
    out: &mut Vec<SlotId>,
) {
    let (dq, dr) = building::HEX_EDGE_OFFSETS[edge_idx];
    let neighbor = AxialCoord {
        q: coord.q + dq,
        r: coord.r + dr,
    };
    let full_slot = SlotId::Full(neighbor);
    if active_slots.contains(&full_slot) {
        out.push(full_slot);
    }
    let rhombus_slot = SlotId::Rhombus(neighbor, OPPOSITE_RHOMBUSES[edge_idx]);
    if active_slots.contains(&rhombus_slot) {
        out.push(rhombus_slot);
    }
}

fn cascade_bonus_for_slot(gains: &[(SlotId, u8)], slot: SlotId, max_bonus: u8) -> i16 {
    gains
        .iter()
        .find(|&&(s, _)| s == slot)
        .map_or(0, |&(_, gain)| gain.min(max_bonus) as i16)
}

fn module_approx_pos(vb: &VisibleBase, slot: SlotId, hex_size: f32) -> (f32, f32) {
    if vb.center_visible {
        arena::slot_world_pos(vb.pos.x, vb.pos.y, slot, hex_size)
    } else {
        (vb.pos.x, vb.pos.y)
    }
}

fn compare_candidates(a: &ModuleCandidate, b: &ModuleCandidate) -> std::cmp::Ordering {
    a.rank
        .cmp(&b.rank)
        .then_with(|| a.hp_ratio.total_cmp(&b.hp_ratio))
        .then_with(|| a.dist.total_cmp(&b.dist))
}
