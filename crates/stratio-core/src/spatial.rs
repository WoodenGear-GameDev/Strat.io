//! Детерминированная пространственная сетка `SpatialGrid<T>` (`docs/architecture.md` §3, §8).
//! Построена поверх плоского `Vec<Vec<T>>` без `HashMap`/`BTreeMap` и без сторонних крейтов.
//! Сортировка и дедупликация результатов `query_circle` гарантируют 100% детерминизм для `stratio-sim`.

/// Универсальная равномерная 2D-сетка для быстрого поиска объектов в круге (broad-phase).
/// Хранит плоскую решётку `side × side` с центром арены `(0, 0)` в середине.
pub struct SpatialGrid<T> {
    map_radius: f32,
    cell_size: f32,
    side: usize,
    cells: Vec<Vec<T>>,
}

/// Набор переиспользуемых сеток на уровне `WorldState` (zero-alloc между тиками).
pub(crate) struct SpatialScratch {
    pub(crate) colliders: SpatialGrid<usize>,
    pub(crate) drones: SpatialGrid<usize>,
    pub(crate) crystals: SpatialGrid<usize>,
    pub(crate) statics: SpatialGrid<usize>,
}

impl SpatialScratch {
    /// Создаёт набор сеток под геометрию арены из `BalanceConfig`.
    pub(crate) fn new(map_radius: f32, cell_size: f32) -> Self {
        Self {
            colliders: SpatialGrid::new(map_radius, cell_size),
            drones: SpatialGrid::new(map_radius, cell_size),
            crystals: SpatialGrid::new(map_radius, cell_size),
            statics: SpatialGrid::new(map_radius, cell_size),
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
