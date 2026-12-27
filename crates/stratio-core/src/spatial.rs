//! Детерминированная пространственная сетка `SpatialGrid<T>` (`docs/architecture.md` §3, §8).
//! Построена поверх плоского `Vec<Vec<T>>` без `HashMap`/`BTreeMap` и без сторонних крейтов.
//! Дедупликация через массив поколений (`QueryStamp`) гарантирует 100% детерминизм без `sort_unstable` и `dedup`.

/// Размер ячейки пространственной сетки `SpatialGrid` в мировых пикселях (чистая оптимизация broad-phase).
pub const SPATIAL_CELL_SIZE: f32 = 200.0;

/// Универсальная равномерная 2D-сетка для быстрого поиска объектов в круге (broad-phase).
/// Хранит плоскую решётку `side × side` с центром арены `(0, 0)` в середине.
pub struct SpatialGrid<T> {
    map_radius: f32,
    cell_size: f32,
    side: usize,
    cells: Vec<Vec<T>>,
}

/// Массив поколений (`stamp`) для O(1) дедупликации индексов без сортировки и аллокаций.
pub struct QueryStamp {
    marks: Vec<u32>,
    epoch: u32,
}

impl QueryStamp {
    /// Создаёт пустой буфер поколений (расширяется лениво по максимальному индексу).
    pub fn new() -> Self {
        Self {
            marks: Vec::new(),
            epoch: 0,
        }
    }

    /// Выдаёт следующее уникальное поколение; при переполнении `u32` безопасно сбрасывает метки.
    pub fn next_gen(&mut self) -> u32 {
        self.epoch = self.epoch.wrapping_add(1);
        if self.epoch == 0 {
            self.marks.fill(0);
            self.epoch = 1;
        }
        self.epoch
    }

    /// Отмечает индекс `idx` текущим поколением `epoch`; возвращает `true`, если индекс встречен впервые.
    #[inline]
    pub fn mark(&mut self, idx: usize, epoch: u32) -> bool {
        if self.marks.len() <= idx {
            self.marks.resize(idx + 1, 0);
        }
        if self.marks[idx] == epoch {
            false
        } else {
            self.marks[idx] = epoch;
            true
        }
    }
}

/// Тип временного коллайдера в едином проходе физики (`collisions.rs`).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ColliderKind {
    BaseDisk,
    Building,
    Shield,
    Attractor,
    Drone,
    Crystal,
}

/// Временная плоская проекция физического круга на один шаг разрешения коллизий (`collisions.rs`).
#[derive(Clone, Copy)]
pub(crate) struct Collider {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) radius: f32,
    pub(crate) owner_id: Option<u32>,
    pub(crate) kind: ColliderKind,
    pub(crate) is_static: bool,
    pub(crate) entity_idx: usize,
}

/// Набор переиспользуемых сеток и рабочих буферов на уровне `WorldState` (zero-alloc между тиками).
pub(crate) struct SpatialScratch {
    pub(crate) colliders: SpatialGrid<usize>,
    pub(crate) drones: SpatialGrid<usize>,
    pub(crate) crystals: SpatialGrid<usize>,
    pub(crate) statics: SpatialGrid<usize>,
    pub(crate) stamp: QueryStamp,
    pub(crate) query_buf: Vec<usize>,
    pub(crate) ally_buf: Vec<usize>,
    pub(crate) collider_items: Vec<Collider>,
    pub(crate) collider_deltas: Vec<(f32, f32)>,
    pub(crate) collider_base_ids: Vec<u32>,
}

impl Default for SpatialScratch {
    fn default() -> Self {
        Self::new(1.0, SPATIAL_CELL_SIZE)
    }
}

impl SpatialScratch {
    /// Создаёт набор сеток и пустых рабочих буферов под геометрию арены из `BalanceConfig`.
    pub(crate) fn new(map_radius: f32, cell_size: f32) -> Self {
        Self {
            colliders: SpatialGrid::new(map_radius, cell_size),
            drones: SpatialGrid::new(map_radius, cell_size),
            crystals: SpatialGrid::new(map_radius, cell_size),
            statics: SpatialGrid::new(map_radius, cell_size),
            stamp: QueryStamp::new(),
            query_buf: Vec::new(),
            ally_buf: Vec::new(),
            collider_items: Vec::new(),
            collider_deltas: Vec::new(),
            collider_base_ids: Vec::new(),
        }
    }
}

impl<T: Copy + Ord> SpatialGrid<T> {
    /// Создаёт пустую сетку на квадрат `[-map_radius, map_radius]²` с шагом `cell_size`.
    pub fn new(map_radius: f32, cell_size: f32) -> Self {
        let safe_radius = map_radius.max(1.0);
        let safe_cell = cell_size.max(1.0);
        let side = ((safe_radius * 2.0) / safe_cell).ceil() as usize + 1;
        Self {
            map_radius: safe_radius,
            cell_size: safe_cell,
            side,
            cells: vec![Vec::new(); side * side],
        }
    }

    /// Очищает все ячейки без освобождения уже выделенной памяти (zero-alloc между тиками).
    pub fn clear(&mut self) {
        for cell in &mut self.cells {
            cell.clear();
        }
    }

    /// Вставляет `item` во все ячейки, которые задевает квадрат `[x - radius, x + radius] × [y - radius, y + radius]`.
    pub fn insert(&mut self, item: T, x: f32, y: f32, radius: f32) {
        let r = radius.max(0.0);
        let (min_cx, max_cx) = self.axis_range(x - r, x + r);
        let (min_cy, max_cy) = self.axis_range(y - r, y + r);
        for cy in min_cy..=max_cy {
            let row = cy * self.side;
            for cx in min_cx..=max_cx {
                self.cells[row + cx].push(item);
            }
        }
    }

    /// Очищает `out`, собирает всех кандидатов из ячеек квадрата `[x - radius, x + radius]²`,
    /// сортирует и удаляет дубликаты для детерминированного обхода крупных объектов.
    pub fn query_circle(&self, x: f32, y: f32, radius: f32, out: &mut Vec<T>) {
        out.clear();
        let r = radius.max(0.0);
        let (min_cx, max_cx) = self.axis_range(x - r, x + r);
        let (min_cy, max_cy) = self.axis_range(y - r, y + r);
        for cy in min_cy..=max_cy {
            let row = cy * self.side;
            for cx in min_cx..=max_cx {
                out.extend_from_slice(&self.cells[row + cx]);
            }
        }
        out.sort_unstable();
        out.dedup();
    }

    /// Переводит интервал мировых координат `[min_val, max_val]` в зажатый диапазон индексов ячеек `[0, side - 1]`.
    fn axis_range(&self, min_val: f32, max_val: f32) -> (usize, usize) {
        let max_idx = (self.side - 1) as isize;
        let lo = (((min_val + self.map_radius) / self.cell_size).floor() as isize)
            .clamp(0, max_idx) as usize;
        let hi = (((max_val + self.map_radius) / self.cell_size).floor() as isize)
            .clamp(0, max_idx) as usize;
        (lo, hi)
    }
}

impl SpatialGrid<usize> {
    /// Очищает `out` и собирает уникальные индексы в квадрате `[x - radius, x + radius]²`
    /// за O(1) на кандидата через массив поколений `stamp` (без `sort_unstable` и `dedup`).
    pub fn query_circle_stamped(
        &self,
        x: f32,
        y: f32,
        radius: f32,
        stamp: &mut QueryStamp,
        out: &mut Vec<usize>,
    ) {
        out.clear();
        let epoch = stamp.next_gen();
        self.extend_circle_stamped(x, y, radius, stamp, epoch, out);
    }

    /// Добавляет в `out` уникальные индексы в квадрате `[x - radius, x + radius]²`,
    /// разделяя одно поколение `epoch` между несколькими последовательными запросами (например, круги обзора).
    pub fn extend_circle_stamped(
        &self,
        x: f32,
        y: f32,
        radius: f32,
        stamp: &mut QueryStamp,
        epoch: u32,
        out: &mut Vec<usize>,
    ) {
        let r = radius.max(0.0);
        let (min_cx, max_cx) = self.axis_range(x - r, x + r);
        let (min_cy, max_cy) = self.axis_range(y - r, y + r);
        for cy in min_cy..=max_cy {
            let row = cy * self.side;
            for cx in min_cx..=max_cx {
                for &idx in &self.cells[row + cx] {
                    if stamp.mark(idx, epoch) {
                        out.push(idx);
                    }
                }
            }
        }
    }
}
