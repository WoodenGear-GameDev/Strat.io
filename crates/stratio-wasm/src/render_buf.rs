//! Упаковка плоских `Vec<f32>` буферов для PixiJS v8 (`stratio-wasm::render_buf`).
//!
//! Вместо создания сотен JS-объектов на каждом кадре (что нагружает сборщик мусора),
//! WASM один раз за кадр заполняет плоские массивы `f32` с фиксированным `stride`,
//! а TypeScript читает их напрямую через `new Float32Array(wasm.memory.buffer, ptr, len)`.

use stratio_core::Building;
use stratio_protocol::{BalanceConfig, BaseSnap, BuildingKind, PlayerId, SlotAddr, hex::hex_to_local};

/// Хранилище всех плоских буферов, читаемых рендером PixiJS на каждом кадре.
pub struct RenderBuffers {
    /// `[cam_x, cam_y, zoom]` (`stride = 3`).
    pub camera: [f32; 3],
    /// `[x, y, kind, slot_rot, level, owner_color, hp_pct, repair_pct, is_paused, is_ghost]` (`stride = 10`).
    pub buildings: Vec<f32>,
    /// `[x, y, kind, slot_rot, is_valid]` (`stride = 5`).
    pub preview: Vec<f32>,
    /// `[base_x, base_y, shield_pct, is_self]` (`stride = 4`).
    pub shields: Vec<f32>,
}

impl RenderBuffers {
    pub fn new(default_zoom: f32) -> Self {
        Self {
            camera: [0.0, 0.0, default_zoom],
            buildings: Vec::new(),
            preview: Vec::new(),
            shields: Vec::new(),
        }
    }

    /// Обновляет 3 числа камеры `[cam_x, cam_y, zoom]`.
    pub fn write_camera(&mut self, x: f32, y: f32, zoom: f32) {
        self.camera[0] = x;
        self.camera[1] = y;
        self.camera[2] = zoom;
    }

    /// Пересобирает буферы щитов/зон и всех зданий видимых баз.
    ///
    /// Для собственной базы использует предсказанный список `own_predicted` (вместе с призраками),
    /// а для чужих баз — авторитарные раскладки из `find_other_layout`.
    pub fn rebuild_scene<'a, F>(
        &mut self,
        bases: &[BaseSnap],
        self_player_id: Option<PlayerId>,
        own_predicted: &[(Building, bool)],
        find_other_layout: F,
        cfg: &BalanceConfig,
    ) where
        F: Fn(PlayerId) -> Option<&'a [Building]>,
    {
        // `clear()` сбрасывает длину в 0, но сохраняет выделенную ёмкость `Vec` — ноль аллокаций на кадре.
        self.shields.clear();
        self.buildings.clear();

        let shield_max = cfg.spawn_protection_sec.max(0.001);
        let hex_size = cfg.hex_size;

        for base in bases {
            let is_self = self_player_id == Some(base.player_id);
            let owner_color = if is_self { 0.0 } else { 1.0 };
            let shield_pct = (base.shield_sec / shield_max).clamp(0.0, 1.0);

            // Запись зоны и стартового щита базы (`stride = 4`).
            self.shields.push(base.x);
            self.shields.push(base.y);
            self.shields.push(shield_pct);
            self.shields.push(if is_self { 1.0 } else { 0.0 });

            if is_self {
                for (b, is_ghost) in own_predicted {
                    push_building(
                        &mut self.buildings,
                        base.x,
                        base.y,
                        hex_size,
                        b,
                        owner_color,
                        *is_ghost,
                    );
                }
            } else if let Some(other_buildings) = find_other_layout(base.player_id) {
                for b in other_buildings {
                    push_building(
                        &mut self.buildings,
                        base.x,
                        base.y,
                        hex_size,
                        b,
                        owner_color,
                        false,
                    );
                }
            }
        }
    }

    /// Очищает буфер превью (прячет зелёный/красный индикатор под курсором).
    pub fn clear_preview(&mut self) {
        self.preview.clear();
    }

    /// Записывает один элемент превью под курсором (`stride = 5`).
    pub fn write_preview(
        &mut self,
        base_x: f32,
        base_y: f32,
        addr: SlotAddr,
        kind: BuildingKind,
        is_valid: bool,
        hex_size: f32,
    ) {
        self.preview.clear();
        let (hx, hy) = hex_to_local(addr.coord, hex_size);
        self.preview.push(base_x + hx);
        self.preview.push(base_y + hy);
        self.preview.push(kind.as_f32());
        self.preview.push(addr.slot.rot_index());
        self.preview.push(if is_valid { 1.0 } else { 0.0 });
    }
}

/// Упаковывает одно здание в `buildings_buf` строго по контракту `stride = 10` (`architecture.md` §5.2).
///
/// Координаты `(base_x + hx, base_y + hy)` — это центр гекса в мировом пространстве:
/// текстуры всех 3 ромбов в `atlas.ts` запечены относительно центра гекса,
/// поэтому спрайт с `anchor(0.5)` встаёт пиксель-в-пиксель без дополнительных сдвигов.
fn push_building(
    buf: &mut Vec<f32>,
    base_x: f32,
    base_y: f32,
    hex_size: f32,
    b: &Building,
    owner_color: f32,
    is_ghost: bool,
) {
    let (hx, hy) = hex_to_local(b.addr.coord, hex_size);
    let hp_pct = if b.max_hp > 0.0 {
        (b.hp / b.max_hp).clamp(0.0, 1.0)
    } else {
        0.0
    };
    buf.push(base_x + hx);
    buf.push(base_y + hy);
    buf.push(b.kind.as_f32());
    buf.push(b.addr.slot.rot_index());
    buf.push(f32::from(b.level));
    buf.push(owner_color);
    buf.push(hp_pct);
    buf.push(if b.repairing { 1.0 } else { 0.0 });
    buf.push(0.0); // `is_paused` — будет использоваться Казармами в Шаге 1.4.
    buf.push(if is_ghost { 1.0 } else { 0.0 });
}
