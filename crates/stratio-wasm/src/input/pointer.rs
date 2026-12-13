//! Трекер указателей (`PointerEvent`): единая обработка мыши, пера и 1–2 пальцев тача.
//! Опирается на docs/client_and_controls.md §3 (пороги клик/драг 6/12 CSS-px и 2-пальцевый `pinch-zoom + пан`).

use crate::camera::{Camera, VisionCircle};

/// Максимум одновременно отслеживаемых указателей (2 пальца для pinch-zoom).
const MAX_ACTIVE_POINTERS: usize = 2;
/// Порог начала перетаскивания для мыши и пера (CSS-пиксели).
const MOUSE_DRAG_THRESHOLD_PX: f32 = 6.0;
/// Порог начала перетаскивания для сенсорного экрана (CSS-пиксели).
const TOUCH_DRAG_THRESHOLD_PX: f32 = 12.0;
/// Минимальное расстояние между пальцами (CSS-пиксели), ниже которого зум не делит на почти ноль.
const MIN_PINCH_DIST_PX: f32 = 1.0;

/// Состояние ввода указателями (мышь, перо, 1–2 пальца тача).
pub struct PointerTracker {
    /// Список нажатых сейчас указателей (не больше `MAX_ACTIVE_POINTERS`).
    active: Vec<ActivePointer>,
    /// Стал ли текущий жест перетаскиванием или 2-пальцевым пинчем (т.е. уже точно не короткий клик).
    dragging: bool,
    /// Предыдущий замер 2-пальцевого пинча (`Some(...)`, пока на экране ровно 2 пальца, иначе `None`).
    prev_pinch: Option<PinchState>,
}

/// Один активный указатель (кнопка мыши или палец, прижатый к экрану).
struct ActivePointer {
    id: i32,
    start_x: f32,
    start_y: f32,
    x: f32,
    y: f32,
    threshold_px: f32,
}

/// Геометрия пары пальцев в момент `pinch-zoom`: экранная середина и расстояние между ними.
/// `#[derive(Clone, Copy)]` разрешает дёшево копировать эти 3 числа (12 байт) при чтении из `Option`.
#[derive(Clone, Copy)]
struct PinchState {
    mid_x: f32,
    mid_y: f32,
    dist: f32,
}

impl PointerTracker {
    /// Создаёт пустой трекер без активных касаний.
    pub fn new() -> Self {
        Self {
            active: Vec::with_capacity(MAX_ACTIVE_POINTERS),
            dragging: false,
            prev_pinch: None,
        }
    }

    /// Возвращает количество удерживаемых сейчас указателей (`0`, `1` или `2`).
    pub fn active_count(&self) -> usize {
        self.active.len()
    }

    /// Регистрирует нажатие мыши, пера или касание пальцем.
    ///
    /// - `pointer_id` — уникальный ID указателя из браузера (`PointerEvent.pointerId`).
    /// - `screen_x`, `screen_y` — экранные координаты внутри канваса (в CSS-пикселях).
    /// - `pointer_type` — строковый срез `&str` из браузера (`"mouse"`, `"touch"` или `"pen"`).
    pub fn on_down(&mut self, pointer_id: i32, screen_x: f32, screen_y: f32, pointer_type: &str) {
        // Порог отличия клика от перетаскивания (docs/client_and_controls.md §3):
        // палец неточный — 12 CSS-px, мышь и перо точные — 6 CSS-px.
        // `match` — аналог `switch`-выражения в Dart 3; `_` ловит все остальные варианты.
        let threshold_px = match pointer_type {
            "touch" => TOUCH_DRAG_THRESHOLD_PX,
            _ => MOUSE_DRAG_THRESHOLD_PX,
        };

        // Если браузер прислал повторный `pointerdown` для уже известного ID — просто обновим его.
        if let Some(existing) = self.find_mut(pointer_id) {
            existing.start_x = screen_x;
            existing.start_y = screen_y;
            existing.x = screen_x;
            existing.y = screen_y;
            existing.threshold_px = threshold_px;
        } else if self.active.len() < MAX_ACTIVE_POINTERS {
            self.active.push(ActivePointer {
                id: pointer_id,
                start_x: screen_x,
                start_y: screen_y,
                x: screen_x,
                y: screen_y,
                threshold_px,
            });
        } else {
            // Третий и последующие пальцы игнорируем, чтобы не ломать 2-пальцевый пинч.
            return;
        }

        // При появлении 2-го пальца немедленно прерываем 1-пальцевый драг и запоминаем базу пинча.
        match self.active.len() {
            1 => {
                self.dragging = false;
                self.prev_pinch = None;
            }
            2 => {
                // 2-пальцевый жест сразу считается перетаскиванием, чтобы отпускание пальцев не вызвало клик.
                self.dragging = true;
                self.prev_pinch = self.current_pinch();
            }
            _ => {}
        }
    }

    /// Обрабатывает перемещение активного указателя и при необходимости двигает/зумит `camera`.
    ///
    /// Возвращает `true`, если камера реально изменилась (тогда TS обновит контейнер `world`),
    /// и `false`, если это просто движение курсора без нажатия или сдвиг ещё меньше порога.
    pub fn on_move(
        &mut self,
        pointer_id: i32,
        screen_x: f32,
        screen_y: f32,
        camera: &mut Camera,
        vision_circles: &[VisionCircle],
    ) -> bool {
        // Если этого `pointer_id` нет среди нажатых (например, мышь просто наведена на канвас) —
        // камеру не трогаем.
        let Some(pointer) = self.find_mut(pointer_id) else {
            return false;
        };

        let dx = screen_x - pointer.x;
        let dy = screen_y - pointer.y;
        pointer.x = screen_x;
        pointer.y = screen_y;
        // Вычисляем числа сейчас, чтобы мутабельная ссылка `pointer` на `self` сразу освободилась
        // (после этой строки можно снова читать `self.active.len()` и менять `self.dragging`).
        let dist_from_start = (pointer.x - pointer.start_x).hypot(pointer.y - pointer.start_y);
        let threshold_px = pointer.threshold_px;

        match self.active.len() {
            1 => {
                // Проверяем, отошёл ли указатель от точки нажатия дальше порога `threshold_px`.
                // `hypot(a, b)` считает длину гипотенузы `sqrt(a*a + b*b)`.
                if !self.dragging {
                    if dist_from_start < threshold_px {
                        return false;
                    }
                    self.dragging = true;
                }

                camera.pan_by_screen(dx, dy, vision_circles);
                true
            }
            2 => self.apply_pinch(camera, vision_circles),
            _ => false,
        }
    }

    /// Завершает касание или отпускание кнопки мыши (`pointerup`).
    /// Возвращает `Some((x, y))` с экранными координатами, если это был короткий клик/тап
    /// (1 указатель, без перетаскивания и без 2-пальцевого пинча), иначе `None`.
    pub fn on_up(&mut self, pointer_id: i32) -> Option<(f32, f32)> {
        let click_pos =
            if self.active.len() == 1 && !self.dragging && self.active[0].id == pointer_id {
                Some((self.active[0].x, self.active[0].y))
            } else {
                None
            };

        self.remove_pointer(pointer_id);
        click_pos
    }

    /// Отменяет касание, если его прервала система или браузер (`pointercancel`).
    pub fn on_cancel(&mut self, pointer_id: i32) {
        self.remove_pointer(pointer_id);
    }

    /// Применяет одновременный пан (по сдвигу центра) и зум (по изменению расстояния)
    /// между двумя активными пальцами.
    fn apply_pinch(&mut self, camera: &mut Camera, vision_circles: &[VisionCircle]) -> bool {
        let Some(curr) = self.current_pinch() else {
            return false;
        };

        // Если это первый замер — просто сохраняем его как базовый для следующего шага.
        let Some(prev) = self.prev_pinch else {
            self.prev_pinch = Some(curr);
            return false;
        };

        // 1. Пан камеры на сдвиг средней точки между пальцами.
        let mid_dx = curr.mid_x - prev.mid_x;
        let mid_dy = curr.mid_y - prev.mid_y;
        camera.pan_by_screen(mid_dx, mid_dy, vision_circles);

        // 2. Зум строго к текущему центру пинча `(curr.mid_x, curr.mid_y)`.
        // Защита `MIN_PINCH_DIST_PX` не даёт поделить на ноль, если пальцы почти соприкоснулись.
        if prev.dist >= MIN_PINCH_DIST_PX && curr.dist >= MIN_PINCH_DIST_PX {
            let factor = curr.dist / prev.dist;
            camera.zoom_at(curr.mid_x, curr.mid_y, factor, vision_circles);
        }

        self.prev_pinch = Some(curr);
        true
    }

    /// Вычисляет текущую геометрию пинча (середину и расстояние между 2 пальцами).
    /// Возвращает `None`, если на экране не ровно 2 пальца.
    fn current_pinch(&self) -> Option<PinchState> {
        if self.active.len() != 2 {
            return None;
        }

        let a = &self.active[0];
        let b = &self.active[1];
        Some(PinchState {
            mid_x: (a.x + b.x) * 0.5,
            mid_y: (a.y + b.y) * 0.5,
            dist: (b.x - a.x).hypot(b.y - a.y),
        })
    }

    /// Удаляет указатель из списка активных и мягко перепривязывает оставшийся палец,
    /// чтобы после выхода из 2-пальцевого пинча камера не дёрнулась.
    fn remove_pointer(&mut self, pointer_id: i32) {
        // `retain` оставляет только элементы, для которых лямбда `|p| ...` вернула `true`
        // (аналог `active.retainWhere((p) => p.id != pointerId)` в Dart).
        self.active.retain(|p| p.id != pointer_id);
        self.prev_pinch = None;
        if self.active.is_empty() {
            self.dragging = false;
        }

        if let Some(remaining) = self.active.first_mut() {
            remaining.start_x = remaining.x;
            remaining.start_y = remaining.y;
        }
    }

    /// Ищет активный указатель по `pointer_id` и возвращает изменяемую ссылку на него (`Option<&mut ActivePointer>`).
    fn find_mut(&mut self, pointer_id: i32) -> Option<&mut ActivePointer> {
        for pointer in &mut self.active {
            if pointer.id == pointer_id {
                return Some(pointer);
            }
        }
        None
    }
}
