//! Выбор конкретного вражеского модуля под снос отдельно для отряда дронов и для турелей базы.
//! Использует единую сортировку `(ранг_с_бонусом_BFS, остаток_HP, дистанция)` и честный 1-шаговый BFS
//! строго по `vb.visible_modules` с кэшированием в `SeenBase` (пересчёт только при смене числа модулей).

use std::collections::{BTreeSet, VecDeque};

use crate::arena;
use crate::building;
use crate::command::GameCommand;
use crate::config::{BalanceConfig, BotArchetypeConfig};
use crate::world::BaseMotion;
use stratio_types::{
    AxialCoord, BuildingKind, DroneKind, OrderTarget, SlotId, StaticTargetRef, TargetSlot,
};

use super::memory::BotMemory;
use super::perception::{BotView, Point, SeenBase, VisibleBase, VisibleModule};

/// 6 направлений к соседним гексам в аксиальных координатах (совпадают с `grid::axial`).
const HEX_DIRS: [(i32, i32); 6] = [(1, 0), (1, -1), (0, -1), (-1, 0), (-1, 1), (0, 1)];
/// Максимальный сдвиг ранга за BFS-каскад (чтобы не ломать добивание Ядра `< 60%`).
const MAX_CASCADE_RANK_BONUS: u8 = 3;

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
    let finish_hp = balance.ai.tactics.hq_finish_focus_hp;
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
    let hex_size = balance.world.hex_size;

    vb.visible_modules
        .iter()
        .map(|m| {
            let base_rank = drone_base_rank(m.kind, arch.role.prefer_node_snipe, raiders_majority);
            let bonus = cascade_bonus_for_slot(&gains, m.slot);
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
    let tac = &balance.ai.tactics;
    let cur_building_focus = match base.motion {
        BaseMotion::Order {
            target: OrderTarget::Focus(StaticTargetRef::Building(ts)),
            ..
        } => Some(ts),
        _ => None,
    };

    // В рое дронов отпускаем фокус на здание, чтобы Plasma могла бить по рою.
    if enemy_swarm >= tac.turret_plasma_swarm_min {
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
    let finish_hp = tac.hq_finish_focus_hp;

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
                turret_base_rank(m.kind) - cascade_bonus_for_slot(&gains, m.slot)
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

/// Базовый ранг модуля для отряда дронов (Движок поднят выше Казармы; `0` = самый важный).
fn drone_base_rank(kind: BuildingKind, prefer_node_snipe: bool, raiders_majority: bool) -> i16 {
    if prefer_node_snipe {
        if raiders_majority {
            match kind {
                BuildingKind::Generator => 0,
                BuildingKind::Node => 1,
                BuildingKind::Engine => 2,
                BuildingKind::Barracks => 3,
                _ => 4,
            }
        } else {
            match kind {
                BuildingKind::Node => 0,
                BuildingKind::Engine => 1,
                BuildingKind::Generator => 2,
                BuildingKind::Barracks => 3,
                _ => 4,
            }
        }
    } else if raiders_majority {
        match kind {
            BuildingKind::Generator => 0,
            BuildingKind::Engine => 1,
            BuildingKind::Barracks => 2,
            BuildingKind::Turret => 3,
            BuildingKind::Node => 4,
            BuildingKind::Hq => 5,
        }
    } else {
        match kind {
            BuildingKind::Engine => 0,
            BuildingKind::Barracks => 1,
            BuildingKind::Turret => 2,
            BuildingKind::Node => 3,
            BuildingKind::Hq => 4,
            BuildingKind::Generator => 5,
        }
    }
}

/// Базовый ранг модуля для турелей в дуэли база-на-базу (сначала снимаем входящий огонь и скорость).
fn turret_base_rank(kind: BuildingKind) -> i16 {
    match kind {
        BuildingKind::Turret => 0,
        BuildingKind::Engine => 1,
        BuildingKind::Node => 2,
        BuildingKind::Barracks => 3,
        BuildingKind::Hq => 4,
        BuildingKind::Generator => 5,
    }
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

/// Честный 1-шаговый BFS по видимым модулям врага (повторяет правило `building/destruction.rs`).
fn update_seen_cascade(vb: &VisibleBase, seen: &mut SeenBase, balance: &BalanceConfig) {
    let hq_lv = vb.hq_level.unwrap_or(seen.hq_level);
    let hq_slot = SlotId::Full(AxialCoord { q: 0, r: 0 });
    let all_slots: BTreeSet<SlotId> = vb.visible_modules.iter().map(|m| m.slot).collect();
    if !all_slots.contains(&hq_slot) {
        seen.cascade_visible_count = vb.visible_modules.len();
        seen.cascade_gains.clear();
        return;
    }

    let base_nodes: Vec<AxialCoord> = vb
        .visible_modules
        .iter()
        .filter(|m| m.kind == BuildingKind::Node)
        .map(|m| m.slot.coord())
        .collect();
    let full_open = building::compute_open_hexes(hq_lv, &base_nodes, balance);

    let mut gains = Vec::new();
    for m in &vb.visible_modules {
        if m.kind == BuildingKind::Hq {
            continue;
        }
        let open_after;
        let open_hexes = if m.kind == BuildingKind::Node {
            let rem_nodes: Vec<AxialCoord> = vb
                .visible_modules
                .iter()
                .filter(|other| other.kind == BuildingKind::Node && other.slot != m.slot)
                .map(|other| other.slot.coord())
                .collect();
            open_after = building::compute_open_hexes(hq_lv, &rem_nodes, balance);
            &open_after
        } else {
            &full_open
        };

        let reachable = count_reachable_visible(&vb.visible_modules, &all_slots, open_hexes, m.slot);
        let remaining_other = vb.visible_modules.len().saturating_sub(1);
        let collapsed = remaining_other.saturating_sub(reachable);
        if collapsed >= 1 {
            gains.push((m.slot, collapsed.min(u8::MAX as usize) as u8));
        }
    }

    seen.cascade_visible_count = vb.visible_modules.len();
    seen.cascade_gains = gains;
}

/// Считает число видимых модулей, достижимых от Ядра `(0, 0)` внутри `open_hexes` без `skip_slot`.
fn count_reachable_visible(
    modules: &[VisibleModule],
    all_slots: &BTreeSet<SlotId>,
    open_hexes: &BTreeSet<AxialCoord>,
    skip_slot: SlotId,
) -> usize {
    let hq_slot = SlotId::Full(AxialCoord { q: 0, r: 0 });
    let mut visited = BTreeSet::new();
    let mut queue = VecDeque::new();
    visited.insert(hq_slot);
    queue.push_back(hq_slot);

    while let Some(cur) = queue.pop_front() {
        let cur_coord = cur.coord();
        // Соседи в том же гексе (для ромбов) и в 6 соседних гексах по аксиальным координатам.
        for other in modules {
            let slot = other.slot;
            if slot == skip_slot || visited.contains(&slot) {
                continue;
            }
            let oc = slot.coord();
            if !open_hexes.contains(&oc) || !all_slots.contains(&slot) {
                continue;
            }
            let adjacent = if oc == cur_coord {
                true
            } else {
                HEX_DIRS
                    .iter()
                    .any(|&(dq, dr)| cur_coord.q + dq == oc.q && cur_coord.r + dr == oc.r)
            };
            if adjacent && visited.insert(slot) {
                queue.push_back(slot);
            }
        }
    }
    visited.len()
}

fn cascade_bonus_for_slot(gains: &[(SlotId, u8)], slot: SlotId) -> i16 {
    gains
        .iter()
        .find(|&&(s, _)| s == slot)
        .map_or(0, |&(_, gain)| gain.min(MAX_CASCADE_RANK_BONUS) as i16)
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
