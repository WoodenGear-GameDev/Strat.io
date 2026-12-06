//! Математика плоских гексов (flat-top) и 3 ромбов внутри гекса.
//!
//! Этот модуль общий для сервера (`stratio-core`, `stratio-game`), клиентского
//! WASM (`stratio-wasm`) и рендера: все слои пользуются одними и теми же
//! формулами, поэтому хит-тест курсора на клиенте на 100% совпадает с проверкой
//! на сервере.
//!
//! # Ориентация (flat-top)
//! Вершины гекса `V0..V5` расположены на углах `0°, 60°, 120°, 180°, 240°, 300°`
//! относительно центра `C` (в экранных координатах `+X` вправо, `+Y` вниз):
//! - `Rhombus(0)` = `(C, V0, V1, V2)` — внешние рёбра к `(q+1, r)` и `(q, r+1)`
//! - `Rhombus(1)` = `(C, V2, V3, V4)` — внешние рёбра к `(q-1, r+1)` и `(q-1, r)`
//! - `Rhombus(2)` = `(C, V4, V5, V0)` — внешние рёбра к `(q, r-1)` и `(q+1, r-1)`

use serde::{Deserialize, Serialize};

/// Константа `sqrt(3)` для быстрого перевода между аксиальными и мировыми координатами.
pub const SQRT_3: f32 = 1.732_050_8;

/// Аксиальные координаты гекса `(q, r)` относительно Ядра базы `(0, 0)`.
///
/// Тип `i8` достаточен для всех колец застройки (диапазон `-128..=127`)
/// и делает сетевые сообщения максимально компактными.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct HexCoord {
    pub q: i8,
    pub r: i8,
}

impl HexCoord {
    /// Создаёт координату гекса.
    pub const fn new(q: i8, r: i8) -> Self {
        Self { q, r }
    }

    /// Центральный гекс базы, в котором всегда стоит Ядро.
    pub const ORIGIN: Self = Self { q: 0, r: 0 };

    /// Гексовое расстояние (количество шагов по сетке) до другого гекса.
    ///
    /// Используется для проверки кольца застройки вокруг Ядра:
    /// в кубических координатах `(q, r, s = -q - r)` расстояние равно
    /// `(|dq| + |dr| + |ds|) / 2`.
    pub const fn distance(self, other: Self) -> u8 {
        let dq = (self.q as i16 - other.q as i16).abs();
        let dr = (self.r as i16 - other.r as i16).abs();
        let ds = (-(self.q as i16) - (self.r as i16)
            - (-(other.q as i16) - (other.r as i16)))
            .abs();
        ((dq + dr + ds) / 2) as u8
    }
}

/// Позиция здания внутри одного гекса.
///
/// Крупные здания (Ядро, а позже Турели и Казармы) занимают `Slot::Full`,
/// а Генераторы занимают треть гекса — `Slot::Rhombus(0 | 1 | 2)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Slot {
    /// Полный гекс целиком.
    Full,
    /// Один из трёх ромбов (`0`, `1` или `2`), делящих гекс на 3 равные части.
    Rhombus(u8),
}

impl Slot {
    /// Проверяет, что индекс ромба валиден (`0..=2`).
    ///
    /// Защищает сервер от подделанных клиентских пакетов с `Slot::Rhombus(99)`.
    pub const fn is_valid(self) -> bool {
        match self {
            Self::Full => true,
            Self::Rhombus(idx) => idx < 3,
        }
    }

    /// Возвращает числовой код ориентации для рендер-буфера WASM:
    /// `0.0` для `Full` и `Rhombus(0)`, `1.0` для `Rhombus(1)`, `2.0` для `Rhombus(2)`.
    pub const fn rot_index(self) -> f32 {
        match self {
            Self::Full | Self::Rhombus(0) => 0.0,
            Self::Rhombus(1) => 1.0,
            Self::Rhombus(_) => 2.0,
        }
    }
}

/// Полный адрес слота на сетке базы: координаты гекса + слот внутри него.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SlotAddr {
    pub coord: HexCoord,
    pub slot: Slot,
}

impl SlotAddr {
    pub const fn new(coord: HexCoord, slot: Slot) -> Self {
        Self { coord, slot }
    }

    /// Адрес Ядра базы — всегда полный гекс `(0, 0)`.
    pub const CORE: Self = Self {
        coord: HexCoord::ORIGIN,
        slot: Slot::Full,
    };
}

/// Описание одного внешнего ребра гекса для таблицы соседства:
/// смещение `(dq, dr)` к соседнему гексу и индекс ромба в этом соседе,
/// который примыкает к тому же общему ребру.
#[derive(Debug, Clone, Copy)]
pub struct HexEdgeNeighbor {
    pub dq: i8,
    pub dr: i8,
    pub opposite_rhombus: u8,
}

/// 6 соседей полного гекса (`Slot::Full`) по порядку рёбер `V0-V1 .. V5-V0`.
///
/// Например, ребро `V0-V1` (угол `30°`) граничит с гексом `(+1, 0)`.
/// В том соседнем гексе к этому же ребру примыкает его ребро `V3-V4`,
/// которое принадлежит `Rhombus(1)` (или полному зданию `Slot::Full`).
pub const FULL_HEX_NEIGHBORS: [HexEdgeNeighbor; 6] = [
    HexEdgeNeighbor { dq: 1, dr: 0, opposite_rhombus: 1 },   // V0-V1 (30°)
    HexEdgeNeighbor { dq: 0, dr: 1, opposite_rhombus: 2 },   // V1-V2 (90°)
    HexEdgeNeighbor { dq: -1, dr: 1, opposite_rhombus: 2 },  // V2-V3 (150°)
    HexEdgeNeighbor { dq: -1, dr: 0, opposite_rhombus: 0 },  // V3-V4 (210°)
    HexEdgeNeighbor { dq: 0, dr: -1, opposite_rhombus: 0 },  // V4-V5 (270°)
    HexEdgeNeighbor { dq: 1, dr: -1, opposite_rhombus: 1 },  // V5-V0 (330°)
];

/// Таблица внешних рёбер каждого из 3 ромбов (`3 × 2` внешних ребра).
///
/// У каждого ромба всего 4 ребра:
/// - 2 внутренних (с двумя другими ромбами в том же гексе);
/// - 2 внешних (из этой таблицы — стыкуются либо с `Slot::Full`,
///   либо с `Slot::Rhombus(opposite_rhombus)` в соседнем гексе).
pub const RHOMBUS_OUTER_EDGES: [[HexEdgeNeighbor; 2]; 3] = [
    // Rhombus(0): (C, V0, V1, V2) -> рёбра V0-V1 и V1-V2
    [
        HexEdgeNeighbor { dq: 1, dr: 0, opposite_rhombus: 1 },
        HexEdgeNeighbor { dq: 0, dr: 1, opposite_rhombus: 2 },
    ],
    // Rhombus(1): (C, V2, V3, V4) -> рёбра V2-V3 и V3-V4
    [
        HexEdgeNeighbor { dq: -1, dr: 1, opposite_rhombus: 2 },
        HexEdgeNeighbor { dq: -1, dr: 0, opposite_rhombus: 0 },
    ],
    // Rhombus(2): (C, V4, V5, V0) -> рёбра V4-V5 и V5-V0
    [
        HexEdgeNeighbor { dq: 0, dr: -1, opposite_rhombus: 0 },
        HexEdgeNeighbor { dq: 1, dr: -1, opposite_rhombus: 1 },
    ],
];

/// Внутренние соседи каждого ромба в том же гексе (`3 × 2` внутренних ребра).
pub const RHOMBUS_INNER_NEIGHBORS: [[u8; 2]; 3] = [
    [1, 2], // Rhombus(0) делит рёбра C-V2 с Rhombus(1) и C-V0 с Rhombus(2)
    [0, 2], // Rhombus(1) делит рёбра C-V2 с Rhombus(0) и C-V4 с Rhombus(2)
    [0, 1], // Rhombus(2) делит рёбра C-V0 с Rhombus(0) и C-V4 с Rhombus(1)
];

/// Переводит аксиальные координаты гекса `(q, r)` в локальные координаты `(x, y)`
/// относительно центра базы `(0, 0)` для flat-top гекса со стороной `a`.
pub fn hex_to_local(coord: HexCoord, hex_size: f32) -> (f32, f32) {
    let q = coord.q as f32;
    let r = coord.r as f32;
    let x = hex_size * 1.5 * q;
    let y = hex_size * SQRT_3 * (r + q * 0.5);
    (x, y)
}

/// Возвращает геометрический центр конкретного слота `addr` в локальных координатах базы.
///
/// - Для `Slot::Full` это центр самого гекса.
/// - Для `Slot::Rhombus(0..=2)` это середина диагонали ромба `C -> V_{2*i+1}`,
///   смещённая от центра гекса на `0.5 * hex_size` под углом `60°`, `180°` или `300°`.
///
/// Используется для точных дистанций стрельбы турелей, полёта снарядов и полосок HP.
pub fn slot_center_local(addr: SlotAddr, hex_size: f32) -> (f32, f32) {
    let (cx, cy) = hex_to_local(addr.coord, hex_size);
    match addr.slot {
        Slot::Full => (cx, cy),
        Slot::Rhombus(0) => (cx + hex_size * 0.25, cy + hex_size * (SQRT_3 * 0.25)),
        Slot::Rhombus(1) => (cx - hex_size * 0.5, cy),
        Slot::Rhombus(_) => (cx + hex_size * 0.25, cy - hex_size * (SQRT_3 * 0.25)),
    }
}

/// Переводит локальную точку `(lx, ly)` относительно центра базы в `(HexCoord, rhombus_idx)`.
///
/// Работает без тригонометрии:
/// 1. Вычисляет дробные аксиальные координаты и округляет их в кубическом пространстве.
/// 2. Определяет один из 3 ромбов через 2 векторных произведения с лучами `V0`, `V2`, `V4`.
///
/// Возвращает `None`, если координаты не конечны (`NaN`/`inf`) или выходят за пределы `i8`.
pub fn local_to_hex_and_rhombus(lx: f32, ly: f32, hex_size: f32) -> Option<(HexCoord, u8)> {
    if !lx.is_finite() || !ly.is_finite() || !hex_size.is_finite() || hex_size <= 0.0 {
        return None;
    }

    // Обратная матрица к `hex_to_local` для flat-top гексов.
    let qf = (2.0 / 3.0) * lx / hex_size;
    let rf = ((-1.0 / 3.0) * lx + (SQRT_3 / 3.0) * ly) / hex_size;
    let sf = -qf - rf;

    // Стандартное кубическое округление: поправляем координату с наибольшей ошибкой,
    // чтобы сохранялось инвариантное равенство `q + r + s == 0`.
    let mut rq = qf.round();
    let mut rr = rf.round();
    let rs = sf.round();

    let dq = (rq - qf).abs();
    let dr = (rr - rf).abs();
    let ds = (rs - sf).abs();

    if dq > dr && dq > ds {
        rq = -rr - rs;
    } else if dr > ds {
        rr = -rq - rs;
    }

    let q_i32 = rq as i32;
    let r_i32 = rr as i32;
    if q_i32 < i8::MIN as i32
        || q_i32 > i8::MAX as i32
        || r_i32 < i8::MIN as i32
        || r_i32 > i8::MAX as i32
    {
        return None;
    }

    let coord = HexCoord::new(q_i32 as i8, r_i32 as i8);
    let (cx, cy) = hex_to_local(coord, hex_size);
    let dx = lx - cx;
    let dy = ly - cy;

    // Разделяем плоскость вокруг центра гекса тремя лучами:
    // V0 (0°), V2 (120°), V4 (240°).
    // Знаки линейных комбинаций `dy`, `sqrt(3)*dx + dy` и `sqrt(3)*dx - dy`
    // однозначно задают сектор [0°, 120°), [120°, 240°) или [240°, 360°).
    let rhombus_idx = if dy >= 0.0 && SQRT_3 * dx + dy >= 0.0 {
        0
    } else if dy < 0.0 && SQRT_3 * dx - dy > 0.0 {
        2
    } else {
        1
    };

    Some((coord, rhombus_idx))
}

/// Переводит мировую точку `(wx, wy)` в слот конкретной базы с центром `(base_x, base_y)`.
///
/// Если `want_full == true`, возвращает `Slot::Full`, иначе `Slot::Rhombus(idx)`.
pub fn world_to_slot(
    wx: f32,
    wy: f32,
    base_x: f32,
    base_y: f32,
    hex_size: f32,
    want_full: bool,
) -> Option<SlotAddr> {
    let (coord, rhombus_idx) = local_to_hex_and_rhombus(wx - base_x, wy - base_y, hex_size)?;
    let slot = if want_full {
        Slot::Full
    } else {
        Slot::Rhombus(rhombus_idx)
    };
    Some(SlotAddr::new(coord, slot))
}

/// Проверяет, имеют ли два слота `a` и `b` **общее ребро** (правило стыковки базы).
///
/// Работает строго по константным таблицам `FULL_HEX_NEIGHBORS`, `RHOMBUS_OUTER_EDGES`
/// и `RHOMBUS_INNER_NEIGHBORS` — без тригонометрии и без аллокаций.
pub fn shares_edge(a: SlotAddr, b: SlotAddr) -> bool {
    if !a.slot.is_valid() || !b.slot.is_valid() || a == b {
        return false;
    }

    let dq = b.coord.q as i16 - a.coord.q as i16;
    let dr = b.coord.r as i16 - a.coord.r as i16;

    // Соседние по ребру слоты могут находиться либо в том же гексе,
    // либо в непосредственно смежном гексе (разница по q и r не больше 1).
    if dq.abs() > 1 || dr.abs() > 1 {
        return false;
    }
    let dq = dq as i8;
    let dr = dr as i8;

    match (a.slot, b.slot) {
        // Два полных гекса: достаточно проверить, что `(dq, dr)` есть среди 6 соседей.
        (Slot::Full, Slot::Full) => FULL_HEX_NEIGHBORS
            .iter()
            .any(|n| n.dq == dq && n.dr == dr),

        // Полный гекс `a` и ромб `b`: `b` должен лежать в одном из 6 соседних гексов
        // и быть именно тем ромбом, который выходит ребром к `a`.
        (Slot::Full, Slot::Rhombus(rb)) => FULL_HEX_NEIGHBORS
            .iter()
            .any(|n| n.dq == dq && n.dr == dr && n.opposite_rhombus == rb),

        // Ромб `a` и полный гекс `b`: `b` должен лежать по одному из 2 внешних рёбер `a`.
        (Slot::Rhombus(ra), Slot::Full) => RHOMBUS_OUTER_EDGES[ra as usize]
            .iter()
            .any(|n| n.dq == dq && n.dr == dr),

        // Два ромба: либо разные ромбы в одном гексе (внутреннее ребро),
        // либо стыкующиеся по одному из 2 внешних рёбер в соседнем гексе.
        (Slot::Rhombus(ra), Slot::Rhombus(rb)) => {
            if dq == 0 && dr == 0 {
                RHOMBUS_INNER_NEIGHBORS[ra as usize].contains(&rb)
            } else {
                RHOMBUS_OUTER_EDGES[ra as usize]
                    .iter()
                    .any(|n| n.dq == dq && n.dr == dr && n.opposite_rhombus == rb)
            }
        }
    }
}
