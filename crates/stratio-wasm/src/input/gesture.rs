//! Единый конечный автомат указателей (`GestureTracker`): клик, пан, свайп-кисть и 2-пальцевый пинч.
//! Опирается на docs/client_and_controls.md §3 и §5 (пороги 6/12 CSS-px, `processed_in_stroke`, pinch-zoom).

use std::collections::HashSet;

use stratio_types::SlotId;

use crate::camera::Camera;

/// Максимум одновременно отслеживаемых указателей (2 пальца для pinch-zoom).
const MAX_ACTIVE_POINTERS: usize = 2;
/// Порог начала перетаскивания для мыши/пера и сенсорного экрана (CSS-пиксели).
const MOUSE_DRAG_THRESHOLD_PX: f32 = 6.0;
const TOUCH_DRAG_THRESHOLD_PX: f32 = 12.0;
/// Минимальное расстояние между пальцами для безопасного деления при зуме.
const MIN_PINCH_DIST_PX: f32 = 1.0;
/// Порог долгого тапа на сенсорном экране (секунды).
const LONG_PRESS_SEC: f32 = 0.22;
/// Задержка перед показом кольца прогресса, чтобы на быстрых тапах оно не мелькало.
const LONG_PRESS_VISUAL_DELAY_SEC: f32 = 0.07;
/// Максимальная ширина экрана для мобильного одноручного зума по краям (CSS-пиксели).
const MOBILE_MAX_WIDTH_PX: f32 = 760.0;
/// Ширина полосы захвата вдоль левого и правого края (CSS-пиксели).
const EDGE_ZOOM_HIT_W_PX: f32 = 36.0;
/// Полувысота зоны захвата вертикального свайпа вокруг центра шкалы (CSS-пиксели).
const EDGE_ZOOM_HALF_H_PX: f32 = 76.0;
/// Минимальное отношение |dy| / |dx| для распознавания вертикального свайпа зума.
const EDGE_ZOOM_ANGLE_RATIO: f32 = 1.25;
/// Чувствительность логарифмического зума (~185 px свайпа на весь диапазон `0.55..1.85`).
const EDGE_ZOOM_SENSITIVITY: f32 = 0.0065;

/// Подтверждённый короткий клик/тап (без пана, кисти и 2-пальцевого пинча).
#[derive(Clone, Copy)]
pub struct TapEvent {
    pub x: f32,
    pub y: f32,
    pub button: i16,
    pub is_touch: bool,
}

/// Результат движения указателя `on_move`.
pub enum MoveOutcome {
    None,
    CameraMoved,
    EdgeZoomed { crossed_default: bool },
    BrushPoints(Vec<(f32, f32)>),
}

/// Один прижатый к экрану указатель с собственной кнопкой и типом устройства.
struct ActivePointer {
    id: i32,
    start_x: f32,
    start_y: f32,
    x: f32,
    y: f32,
    button: i16,
    is_touch: bool,
}

/// Взаимоисключающее состояние текущего жеста.
enum GestureKind {
    Idle,
    /// Нажат 1 указатель, сдвиг ещё меньше порога клик/драг.
    Press { held_sec: f32 },
    /// Долгий тап уже сработал — отпускание не порождает обычный `TapEvent`.
    LongPressed,
    /// 1-пальцевое перетаскивание карты.
    Pan,
    /// Одноручный вертикальный зум по краю экрана (`-1` = левый край, `1` = правый край).
    EdgeZoom { side: i8 },
    /// Непрерывный штрих инструмента по слотам своей базы.
    Brush {
        prev_world: (f32, f32),
        processed: HashSet<SlotId>,
    },
    /// 2-пальцевый одновременный пан + зум.
    Pinch { mid_x: f32, mid_y: f32, dist: f32 },
}

/// Управляет всеми активными `PointerEvent` и текущим жестом `GestureKind`.
pub struct GestureTracker {
    active: Vec<ActivePointer>,
    kind: GestureKind,
}

impl GestureTracker {
    pub fn new() -> Self {
        Self {
            active: Vec::with_capacity(MAX_ACTIVE_POINTERS),
            kind: GestureKind::Idle,
        }
    }

    pub fn has_active(&self) -> bool {
        !self.active.is_empty()
    }

    pub fn is_pinch(&self) -> bool {
        matches!(self.kind, GestureKind::Pinch { .. })
    }

    /// Возвращает активную сторону одноручного зума (`-1` = левый, `1` = правый, `0` = неактивен).
    pub fn edge_zoom_side(&self) -> i8 {
        match self.kind {
            GestureKind::EdgeZoom { side } => side,
            _ => 0,
        }
    }

    pub fn is_touch_pointer(&self, id: i32) -> bool {
        self.active.iter().any(|p| p.id == id && p.is_touch)
    }

    /// Накапливает время удержания одиночного `touch`-указателя (`button == 0`).
    /// По достижении `LONG_PRESS_SEC` переводит жест в `LongPressed` и возвращает `(x, y)`.
    pub fn tick_long_press(&mut self, dt_sec: f32) -> Option<(f32, f32)> {
        if self.active.len() != 1 {
            return None;
        }
        let p = &self.active[0];
        if !p.is_touch || p.button != 0 {
            return None;
        }
        if let GestureKind::Press { ref mut held_sec } = self.kind {
            *held_sec += dt_sec;
            if *held_sec >= LONG_PRESS_SEC {
                let pos = (p.x, p.y);
                self.kind = GestureKind::LongPressed;
                return Some(pos);
            }
        }
        None
    }

    /// Возвращает `(screen_x, screen_y, progress 0..=1)` во время удержания одиночного тапа,
    /// как только удержание превысит `LONG_PRESS_VISUAL_DELAY_SEC`.
    pub fn long_press_progress(&self) -> Option<(f32, f32, f32)> {
        if self.active.len() != 1 {
            return None;
        }
        let p = &self.active[0];
        if !p.is_touch || p.button != 0 {
            return None;
        }
        if let GestureKind::Press { held_sec } = self.kind
            && held_sec >= LONG_PRESS_VISUAL_DELAY_SEC
        {
            let span = (LONG_PRESS_SEC - LONG_PRESS_VISUAL_DELAY_SEC).max(0.01);
            let progress = ((held_sec - LONG_PRESS_VISUAL_DELAY_SEC) / span).clamp(0.0, 1.0);
            return Some((p.x, p.y, progress));
        }
        None
    }

    /// Полностью сбрасывает активные указатели и текущий жест (при переподключении/сбросе матча).
    pub fn clear(&mut self) {
        self.active.clear();
        self.kind = GestureKind::Idle;
    }

    /// Регистрирует нажатие указателя. Если `brush_world == Some((wx, wy))` и это 1-й указатель,
    /// немедленно переводит жест в `Brush`. Возвращает `true`, если стартовал штрих кисти.
    pub fn on_down(
        &mut self,
        id: i32,
        screen_x: f32,
        screen_y: f32,
        is_touch: bool,
        button: i16,
        brush_world: Option<(f32, f32)>,
    ) -> bool {
        if let Some(p) = self.find_mut(id) {
            p.start_x = screen_x;
            p.start_y = screen_y;
            p.x = screen_x;
            p.y = screen_y;
            p.button = button;
            p.is_touch = is_touch;
        } else if self.active.len() < MAX_ACTIVE_POINTERS {
            self.active.push(ActivePointer {
                id,
                start_x: screen_x,
                start_y: screen_y,
                x: screen_x,
                y: screen_y,
                button,
                is_touch,
            });
        } else {
            return false;
        }

        if self.active.len() == 2 {
            let (mid_x, mid_y, dist) = pinch_metrics(&self.active);
            self.kind = GestureKind::Pinch { mid_x, mid_y, dist };
            return false;
        }

        if let Some(world_pos) = brush_world {
            self.kind = GestureKind::Brush {
                prev_world: world_pos,
                processed: HashSet::new(),
            };
            true
        } else {
            self.kind = GestureKind::Press { held_sec: 0.0 };
            false
        }
    }

    /// Помечает слот как обработанный в текущем штрихе кисти (`true` — впервые за штрих).
    pub fn mark_brush_slot(&mut self, slot: SlotId) -> bool {
        match &mut self.kind {
            GestureKind::Brush { processed, .. } => processed.insert(slot),
            _ => false,
        }
    }

    /// Обрабатывает перемещение активного указателя: ведёт кисть, панит или зумит камеру.
    pub fn on_move(
        &mut self,
        id: i32,
        screen_x: f32,
        screen_y: f32,
        max_brush_step: f32,
        camera: &mut Camera,
    ) -> MoveOutcome {
        let Some(p) = self.find_mut(id) else {
            return MoveOutcome::None;
        };
        let dx = screen_x - p.x;
        let dy = screen_y - p.y;
        p.x = screen_x;
        p.y = screen_y;
        let dist_from_start = (p.x - p.start_x).hypot(p.y - p.start_y);
        let is_touch = p.is_touch;
        let button = p.button;
        let start_x = p.start_x;
        let start_y = p.start_y;
        let cur_x = p.x;
        let cur_y = p.y;
        let threshold = if is_touch {
            TOUCH_DRAG_THRESHOLD_PX
        } else {
            MOUSE_DRAG_THRESHOLD_PX
        };

        match &mut self.kind {
            GestureKind::Idle | GestureKind::LongPressed => MoveOutcome::None,
            GestureKind::Press { .. } => {
                if dist_from_start < threshold {
                    return MoveOutcome::None;
                }
                let (view_w, view_h) = camera.viewport();
                let side = if is_touch && button == 0 {
                    edge_zoom_side_at(start_x, start_y, view_w, view_h)
                } else {
                    0
                };
                if side != 0
                    && (cur_y - start_y).abs() > (cur_x - start_x).abs() * EDGE_ZOOM_ANGLE_RATIO
                {
                    self.kind = GestureKind::EdgeZoom { side };
                    // Вверх (`dy < 0`) даёт `factor > 1.0` (приближение), вниз — отдаление.
                    let factor = (-dy * EDGE_ZOOM_SENSITIVITY).exp();
                    let crossed_default = camera.zoom_center(factor);
                    return MoveOutcome::EdgeZoomed { crossed_default };
                }
                self.kind = GestureKind::Pan;
                camera.pan_by_screen(dx, dy);
                MoveOutcome::CameraMoved
            }
            GestureKind::Pan => {
                camera.pan_by_screen(dx, dy);
                MoveOutcome::CameraMoved
            }
            GestureKind::EdgeZoom { .. } => {
                // Вверх (`dy < 0`) даёт `factor > 1.0` (приближение), вниз — отдаление.
                let factor = (-dy * EDGE_ZOOM_SENSITIVITY).exp();
                let crossed_default = camera.zoom_center(factor);
                MoveOutcome::EdgeZoomed { crossed_default }
            }
            GestureKind::Brush { prev_world, .. } => {
                let (wx, wy) = camera.screen_to_world(screen_x, screen_y);
                let points = sample_segment(*prev_world, (wx, wy), max_brush_step);
                *prev_world = (wx, wy);
                MoveOutcome::BrushPoints(points)
            }
            GestureKind::Pinch { mid_x, mid_y, dist } => {
                let (new_mid_x, new_mid_y, new_dist) = pinch_metrics(&self.active);
                camera.pan_by_screen(new_mid_x - *mid_x, new_mid_y - *mid_y);
                if *dist >= MIN_PINCH_DIST_PX && new_dist >= MIN_PINCH_DIST_PX {
                    camera.zoom_at(new_mid_x, new_mid_y, new_dist / *dist);
                }
                *mid_x = new_mid_x;
                *mid_y = new_mid_y;
                *dist = new_dist;
                MoveOutcome::CameraMoved
            }
        }
    }

    /// Завершает указатель (`pointerup`). Возвращает `Some(TapEvent)` строго из состояния `Press`.
    pub fn on_up(&mut self, id: i32) -> Option<TapEvent> {
        let tap = if matches!(self.kind, GestureKind::Press { .. })
            && self.active.len() == 1
            && self.active[0].id == id
        {
            let p = &self.active[0];
            Some(TapEvent {
                x: p.x,
                y: p.y,
                button: p.button,
                is_touch: p.is_touch,
            })
        } else {
            None
        };
        self.remove_pointer(id);
        tap
    }

    /// Отменяет указатель (`pointercancel`).
    pub fn on_cancel(&mut self, id: i32) {
        self.remove_pointer(id);
    }

    fn remove_pointer(&mut self, id: i32) {
        self.active.retain(|p| p.id != id);
        if self.active.is_empty() {
            self.kind = GestureKind::Idle;
        } else {
            // После выхода из 2-пальцевого пинча оставшийся палец продолжает `Pan` без рывка.
            let remaining = &mut self.active[0];
            remaining.start_x = remaining.x;
            remaining.start_y = remaining.y;
            self.kind = GestureKind::Pan;
        }
    }

    fn find_mut(&mut self, id: i32) -> Option<&mut ActivePointer> {
        self.active.iter_mut().find(|p| p.id == id)
    }
}

/// Определяет, попадает ли старт касания в зону одноручного зума (`-1`/`1`) или нет (`0`).
pub fn edge_zoom_side_at(x: f32, y: f32, view_w: f32, view_h: f32) -> i8 {
    if view_w > MOBILE_MAX_WIDTH_PX {
        return 0;
    }
    let cy = (view_h * 0.48).clamp(150.0, (view_h - 190.0).max(150.0));
    if (y - cy).abs() > EDGE_ZOOM_HALF_H_PX {
        return 0;
    }
    if x <= EDGE_ZOOM_HIT_W_PX {
        -1
    } else if x >= view_w - EDGE_ZOOM_HIT_W_PX {
        1
    } else {
        0
    }
}

fn pinch_metrics(active: &[ActivePointer]) -> (f32, f32, f32) {
    let a = &active[0];
    let b = &active[1];
    (
        (a.x + b.x) * 0.5,
        (a.y + b.y) * 0.5,
        (b.x - a.x).hypot(b.y - a.y),
    )
}

/// Разбивает отрезок `(from -> to)` на шаги `<= max_step`, чтобы быстрый свайп не перепрыгивал слоты.
fn sample_segment(from: (f32, f32), to: (f32, f32), max_step: f32) -> Vec<(f32, f32)> {
    let dx = to.0 - from.0;
    let dy = to.1 - from.1;
    let dist = dx.hypot(dy);
    if dist <= max_step || max_step <= 0.0 {
        return vec![to];
    }
    let steps = (dist / max_step).ceil() as usize;
    let mut points = Vec::with_capacity(steps);
    for i in 1..=steps {
        let t = i as f32 / steps as f32;
        points.push((from.0 + dx * t, from.1 + dy * t));
    }
    points
}
