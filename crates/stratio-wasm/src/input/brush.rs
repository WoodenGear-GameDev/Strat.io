//! Состояние непрерывного свайп-штриха для единых клик/свайп-инструментов.
//! Опирается на docs/client_and_controls.md §5:
//! - интерполяция отрезка `(prev_world -> curr_world)` шагом `< R_hex / 2`, чтобы быстрый свайп не перепрыгивал слоты;
//! - защита `processed_in_stroke`: каждый слот обрабатывается максимум один раз за один штрих.

use std::collections::HashSet;

use stratio_core::building::SlotId;

/// Состояние текущего непрерывного штриха (зажатой ЛКМ или 1 пальца внутри буфера базы).
pub struct BrushState {
    /// ID указателя, который сейчас ведёт штрих (`None`, если штрих не активен).
    active_pointer: Option<i32>,
    /// Последняя мировая позиция указателя в текущем штрихе.
    prev_world: (f32, f32),
    /// Слоты, уже обработанные в текущем штрихе (в `Апгрейде` гарантирует ровно `+1` уровень за штрих).
    processed_in_stroke: HashSet<SlotId>,
}

impl BrushState {
    /// Создаёт неактивное состояние кисти.
    pub fn new() -> Self {
        Self {
            active_pointer: None,
            prev_world: (0.0, 0.0),
            processed_in_stroke: HashSet::new(),
        }
    }

    /// Возвращает `true`, если указатель `pointer_id` сейчас ведёт активный штрих.
    pub fn is_active_for(&self, pointer_id: i32) -> bool {
        self.active_pointer == Some(pointer_id)
    }

    /// Начинает новый штрих из мировой точки `(world_x, world_y)` и очищает список обработанных слотов.
    pub fn start(&mut self, pointer_id: i32, world_x: f32, world_y: f32) {
        self.active_pointer = Some(pointer_id);
        self.prev_world = (world_x, world_y);
        self.processed_in_stroke.clear();
    }

    /// Завершает штрих, если отпущен именно тот указатель, который его вёл.
    /// Возвращает `true`, если этот указатель действительно вёл штрих.
    pub fn finish_if(&mut self, pointer_id: i32) -> bool {
        if self.active_pointer == Some(pointer_id) {
            self.cancel();
            true
        } else {
            false
        }
    }

    /// Немедленно прерывает штрих (при появлении 2-го пальца, ПКМ или `pointercancel`).
    pub fn cancel(&mut self) {
        self.active_pointer = None;
        self.processed_in_stroke.clear();
    }

    /// Разбивает отрезок `(prev_world -> (world_x, world_y))` на промежуточные точки
    /// с шагом не больше `max_step` (`< R_hex / 2`) и обновляет `prev_world`.
    pub fn sample_segment(&mut self, world_x: f32, world_y: f32, max_step: f32) -> Vec<(f32, f32)> {
        let (x0, y0) = self.prev_world;
        let dx = world_x - x0;
        let dy = world_y - y0;
        let dist = dx.hypot(dy);
        self.prev_world = (world_x, world_y);

        if dist <= max_step || max_step <= 0.0 {
            return vec![(world_x, world_y)];
        }

        // `ceil()` округляет вверх, чтобы длина каждого шага была строго `<= max_step`.
        let steps = (dist / max_step).ceil() as usize;
        let mut points = Vec::with_capacity(steps);
        for i in 1..=steps {
            let t = i as f32 / steps as f32;
            points.push((x0 + dx * t, y0 + dy * t));
        }
        points
    }

    /// Помечает слот как обработанный в этом штрихе.
    /// Возвращает `true`, если слот встретился впервые в этом штрихе (можно применять действие).
    pub fn mark_processed(&mut self, slot: SlotId) -> bool {
        self.processed_in_stroke.insert(slot)
    }
}
