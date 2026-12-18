//! Поясная раскладка зданий PvP-бота и безопасный выбор слота для осознанной продажи (`Sell`).
//! Работает строго поверх `&BaseGrid` и `&BotView` (без доступа к `&WorldState`).

use std::collections::{BTreeSet, HashSet, VecDeque};

use crate::building::{self, BaseGrid, BuildingKind, SlotId};
use crate::grid::{self, ALL_RHOMBUSES, AxialCoord};

use super::perception::{BotView, Point};

/// Внутренние веса ценности модулей при выборе слота на удаление и вес прироста `open_hexes`.
const SELL_KEEP_SINGLE_GENERATOR: f32 = 1.0;
const SELL_KEEP_COMBAT_BASE: f32 = 3.0;
const SELL_KEEP_LEVEL_STEP: f32 = 2.0;
const SELL_NODE_NEW_HEX_WEIGHT: f32 = 3.0;

/// Кандидат на размещение или продажу с вычисленным приоритетом.
struct SlotCandidate {
    slot: SlotId,
    score: f32,
}

/// Уплотняет Генераторы по `3` ромба в ближний к Ядру гекс, чтобы не дробить целые гексы.
pub fn pick_packed_generator_slot(grid: &BaseGrid, hex_size: f32) -> Option<SlotId> {
    let mut best: Option<SlotCandidate> = None;
    for &coord in grid.open_hexes() {
        let (x, y) = grid::axial_to_pixel(coord, hex_size);
        let dist_hq = x.hypot(y);
        let existing_in_hex = ALL_RHOMBUSES
            .iter()
            .filter(|&&rh| grid.has_building(SlotId::Rhombus(coord, rh)))
            .count() as f32;

        for rh in ALL_RHOMBUSES {
            let slot = SlotId::Rhombus(coord, rh);
            if !building::can_place(grid, slot, BuildingKind::Generator) {
                continue;
            }
            // Подселение к уже стоящим ромбам в том же гексе важнее, чем лишний шаг от Ядра.
            let score = existing_in_hex * (hex_size * 4.0) - dist_hq;
            if best.as_ref().is_none_or(|prev| score > prev.score) {
                best = Some(SlotCandidate { slot, score });
            }
        }
    }
    best.map(|cand| cand.slot)
}

/// Ставит Турель на внешний периметр базы с разносом от уже стоящих Турелей.
pub fn pick_outer_turret_slot(grid: &BaseGrid, hex_size: f32) -> Option<SlotId> {
    let existing = collect_kind_positions(grid, BuildingKind::Turret, hex_size);
    pick_spaced_outer_slot(grid, BuildingKind::Turret, &existing, hex_size)
}

/// Ставит Узел на внешний гекс с разносом от уже стоящих Узлов,
/// пропуская «глухие» слоты, которые не открывают ни одного нового гекса.
pub fn pick_outer_node_slot(
    grid: &BaseGrid,
    hex_size: f32,
    node_hex_radius: i32,
) -> Option<SlotId> {
    let existing = collect_kind_positions(grid, BuildingKind::Node, hex_size);
    let mut best: Option<SlotCandidate> = None;

    for &coord in grid.open_hexes() {
        let slot = SlotId::Full(coord);
        if !building::can_place(grid, slot, BuildingKind::Node) {
            continue;
        }
        let new_open = count_new_open_hexes(grid, coord, node_hex_radius);
        if new_open == 0 {
            continue;
        }
        let (x, y) = grid::axial_to_pixel(coord, hex_size);
        let min_other = if existing.is_empty() {
            0.0
        } else {
            existing
                .iter()
                .map(|pt| (x - pt.x).hypot(y - pt.y))
                .fold(f32::INFINITY, f32::min)
        };
        // Прирост новых открытых гексов приоритетнее чистой дистанции от Ядра.
        let score = (new_open as f32) * hex_size * 2.0 + x.hypot(y) + min_other;
        if best.as_ref().is_none_or(|prev| score > prev.score) {
            best = Some(SlotCandidate { slot, score });
        }
    }
    best.map(|cand| cand.slot)
}

/// Ставит Движок во внутреннее защищённое кольцо, по возможности с тыла от ближайшей видимой угрозы.
pub fn pick_inner_engine_slot(view: &BotView<'_>, hex_size: f32) -> Option<SlotId> {
    let threat = nearest_visible_base(view);
    let mut best: Option<SlotCandidate> = None;

    for &coord in view.me.grid.open_hexes() {
        let slot = SlotId::Full(coord);
        if !building::can_place(&view.me.grid, slot, BuildingKind::Engine) {
            continue;
        }
        let (lx, ly) = grid::axial_to_pixel(coord, hex_size);
        let dist_hq = lx.hypot(ly);
        // Лёгкий бонус за размещение с тыльной стороны от ближайшей видимой базы врага.
        let back_bonus = match threat {
            Some(enemy_pos) => {
                let wx = view.me.x + lx;
                let wy = view.me.y + ly;
                ((wx - enemy_pos.x).hypot(wy - enemy_pos.y)
                    - (view.me.x - enemy_pos.x).hypot(view.me.y - enemy_pos.y))
                    * 0.5
            }
            None => 0.0,
        };
        let score = back_bonus - dist_hq;
        if best.as_ref().is_none_or(|prev| score > prev.score) {
            best = Some(SlotCandidate { slot, score });
        }
    }
    best.map(|cand| cand.slot)
}

/// Ставит Казарму в средний пояс базы (не занимая крайний периметр Турелей).
pub fn pick_mid_barracks_slot(grid: &BaseGrid, hex_size: f32) -> Option<SlotId> {
    let ideal_r = hex_size * 2.2;
    let mut best: Option<SlotCandidate> = None;
    for &coord in grid.open_hexes() {
        let slot = SlotId::Full(coord);
        if !building::can_place(grid, slot, BuildingKind::Barracks) {
            continue;
        }
        let (lx, ly) = grid::axial_to_pixel(coord, hex_size);
        let score = -(lx.hypot(ly) - ideal_r).abs();
        if best.as_ref().is_none_or(|prev| score > prev.score) {
            best = Some(SlotCandidate { slot, score });
        }
    }
    best.map(|cand| cand.slot)
}

/// Считает количество свободных целых гексов, пригодных для постройки крупного модуля.
pub fn count_free_full_hexes(grid: &BaseGrid) -> usize {
    grid.open_hexes()
        .iter()
        .filter(|&&coord| building::can_place(grid, SlotId::Full(coord), BuildingKind::Turret))
        .count()
}

/// Осознанно выбирает наименее ценный модуль для продажи ради освобождения целого гекса под `desired_kind`:
/// - никогда не продаёт модули за Эссенцию (`Hq`, `Node`, `Engine`);
/// - Генератор рассматривается, только если он единственный живой ромб в своём гексе;
/// - под `Node` пропускает внутренние слоты с нулевым приростом `open_hexes` и предпочитает край с максимумом новых гексов;
/// - учитывает `turret_share` архетипа в `keep_cost` Турели/Казармы;
/// - проверяет связность BFS от Ядра `(0, 0)`, чтобы продажа не вызвала каскадное обрушение.
pub fn pick_safe_sell_slot_for_full_hex(
    grid: &BaseGrid,
    desired_kind: BuildingKind,
    turret_share: f32,
    node_hex_radius: i32,
) -> Option<SlotId> {
    let mut best: Option<SlotCandidate> = None;

    for (&slot, b) in grid.buildings() {
        if matches!(b.kind, BuildingKind::Hq | BuildingKind::Node | BuildingKind::Engine) {
            continue;
        }
        if b.kind == BuildingKind::Generator {
            let coord = slot.coord();
            let live_in_hex = ALL_RHOMBUSES
                .iter()
                .filter(|&&rh| grid.has_building(SlotId::Rhombus(coord, rh)))
                .count();
            if live_in_hex > 1 {
                continue;
            }
        }
        let new_open = if desired_kind == BuildingKind::Node {
            let count = count_new_open_hexes(grid, slot.coord(), node_hex_radius);
            if count == 0 {
                continue;
            }
            count
        } else {
            0
        };
        if !is_safe_to_sell(grid, slot) {
            continue;
        }
        let keep_cost = match b.kind {
            BuildingKind::Generator => SELL_KEEP_SINGLE_GENERATOR,
            BuildingKind::Turret => SELL_KEEP_COMBAT_BASE + turret_share,
            BuildingKind::Barracks => SELL_KEEP_COMBAT_BASE + (1.0 - turret_share),
            _ => 10.0,
        } + (b.level as f32) * SELL_KEEP_LEVEL_STEP;
        let score = if desired_kind == BuildingKind::Node {
            (new_open as f32) * SELL_NODE_NEW_HEX_WEIGHT - keep_cost
        } else {
            -keep_cost
        };
        if best.as_ref().is_none_or(|prev| score > prev.score) {
            best = Some(SlotCandidate { slot, score });
        }
    }
    best.map(|cand| cand.slot)
}

/// Считает, сколько новых гексов (ещё не входящих в `grid.open_hexes()`)
/// откроет Узел, поставленный в `coord` с радиусом `node_hex_radius`.
fn count_new_open_hexes(grid: &BaseGrid, coord: AxialCoord, node_hex_radius: i32) -> usize {
    let mut disk = BTreeSet::new();
    grid::insert_hex_disk(coord, node_hex_radius, &mut disk);
    disk.iter()
        .filter(|hex| !grid.open_hexes().contains(hex))
        .count()
}

/// Возвращает `true`, если после удаления `removed_slot` все остальные живые модули
/// базы остаются связными с Ядром `(0, 0)` (слот не является точкой сочленения).
fn is_safe_to_sell(grid: &BaseGrid, removed_slot: SlotId) -> bool {
    let hq_slot = SlotId::Full(AxialCoord { q: 0, r: 0 });
    if removed_slot == hq_slot || !grid.has_building(hq_slot) {
        return false;
    }

    let expected_remaining = grid.buildings().len().saturating_sub(1);
    let mut visited: HashSet<SlotId> = HashSet::with_capacity(expected_remaining);
    let mut queue: VecDeque<SlotId> = VecDeque::new();
    visited.insert(hq_slot);
    queue.push_back(hq_slot);

    while let Some(current) = queue.pop_front() {
        for neighbor in building::adjacent_live_slots(grid, current) {
            if neighbor == removed_slot {
                continue;
            }
            if visited.insert(neighbor) {
                queue.push_back(neighbor);
            }
        }
    }
    visited.len() == expected_remaining
}

fn collect_kind_positions(grid: &BaseGrid, kind: BuildingKind, hex_size: f32) -> Vec<Point> {
    grid.buildings()
        .iter()
        .filter(|(_, b)| b.kind == kind)
        .map(|(&slot, _)| {
            let (x, y) = grid::axial_to_pixel(slot.coord(), hex_size);
            Point { x, y }
        })
        .collect()
}

fn pick_spaced_outer_slot(
    grid: &BaseGrid,
    kind: BuildingKind,
    existing: &[Point],
    hex_size: f32,
) -> Option<SlotId> {
    let mut best: Option<SlotCandidate> = None;
    for &coord in grid.open_hexes() {
        let slot = SlotId::Full(coord);
        if !building::can_place(grid, slot, kind) {
            continue;
        }
        let (x, y) = grid::axial_to_pixel(coord, hex_size);
        let min_other = if existing.is_empty() {
            0.0
        } else {
            existing
                .iter()
                .map(|pt| (x - pt.x).hypot(y - pt.y))
                .fold(f32::INFINITY, f32::min)
        };
        let score = x.hypot(y) + min_other;
        if best.as_ref().is_none_or(|prev| score > prev.score) {
            best = Some(SlotCandidate { slot, score });
        }
    }
    best.map(|cand| cand.slot)
}

fn nearest_visible_base(view: &BotView<'_>) -> Option<Point> {
    view.visible_bases
        .iter()
        .min_by(|a, b| {
            let da = (a.pos.x - view.me.x).hypot(a.pos.y - view.me.y);
            let db = (b.pos.x - view.me.x).hypot(b.pos.y - view.me.y);
            da.total_cmp(&db)
        })
        .map(|vb| vb.pos)
}
