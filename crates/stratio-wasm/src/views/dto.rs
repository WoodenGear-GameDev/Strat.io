//! Сериализуемые DTO-структуры рендера с автогенерацией TypeScript-типов (`tsify-next`).
//! `step_frame` возвращает весь `FrameView` за 1 вызов WASM на кадр без ручного `renderer/types.ts`.

use serde::Serialize;
use tsify_next::Tsify;

use crate::arena_view::BaseOverlayView;

#[derive(Tsify, Serialize)]
#[tsify(into_wasm_abi)]
pub struct ArenaConfigView {
    pub hex_size: f32,
    pub ring1_radius: f32,
    pub ring2_radius: f32,
    pub map_radius: f32,
    pub r_eq: f32,
}

#[derive(Tsify, Serialize)]
pub struct CameraView {
    pub offset_x: f32,
    pub offset_y: f32,
    pub zoom: f32,
}

#[derive(Tsify, Serialize)]
pub struct HoverSnapView {
    pub rhombus: i8,
    pub tool_code: i8,
    pub can_place: bool,
    pub center_x: f32,
    pub center_y: f32,
    pub range: f32,
    pub new_hex_centers: Vec<f32>,
}

#[derive(Tsify, Serialize, Default)]
pub struct BuildingView {
    pub kind: u8,
    pub level: u8,
    pub is_mine: bool,
    pub color_id: u8,
    pub is_ruin: bool,
    pub center_x: f32,
    pub center_y: f32,
    /// Предвычисленный геометрический центр корпуса (для ромба — середина главной диагонали).
    pub mid_x: f32,
    pub mid_y: f32,
    pub rhombus: i8,
    pub hp_ratio: f32,
    pub turret_mode: u8,
    pub turret_angle: f32,
    pub barracks_drone: u8,
    pub repair_progress: f32,
    pub ruin_ratio: f32,
    pub hit_flash: f32,
    pub shake_x: f32,
    pub shake_y: f32,
    pub hq_upgrade_ready: bool,
}

#[derive(Tsify, Serialize)]
pub struct ToolBadgeView {
    pub x: f32,
    pub y: f32,
    /// Положительное = возврат (`+`), отрицательное = трата (`-`), `0` = не участвует.
    pub energy: i32,
    pub essence: i32,
    /// Хватает ли ресурсов на операцию (для сноса всегда `true`).
    pub affordable: bool,
}

#[derive(Tsify, Serialize)]
pub struct ModeToastView {
    pub x: f32,
    pub y: f32,
    pub title: String,
    pub energy_cost: f32,
    pub unit: String,
    pub alpha: f32,
}

#[derive(Tsify, Serialize)]
pub struct DroneView {
    pub id: u32,
    pub x: f32,
    pub y: f32,
    pub heading: f32,
    pub kind: u8,
    pub hp_ratio: f32,
    pub is_mine: bool,
    pub color_id: u8,
    pub overheat: u8,
    pub spawn_progress: f32,
}

#[derive(Tsify, Serialize)]
pub struct AttractorView {
    pub id: u32,
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    pub hp_ratio: f32,
    pub telegraph_progress: f32,
    pub ring: u8,
}

#[derive(Tsify, Serialize)]
pub struct CrystalView {
    pub id: u32,
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    pub hp_ratio: f32,
    pub is_large: bool,
}

#[derive(Tsify, Serialize)]
pub struct RewardBurstView {
    pub x: f32,
    pub y: f32,
    /// `0` = Энергия (золото), `1` = Эссенция (красный).
    pub kind: u8,
    pub amount: f32,
}

#[derive(Tsify, Serialize)]
pub struct ShieldView {
    pub x: f32,
    pub y: f32,
    pub radius: f32,
    pub is_mine: bool,
    pub color_id: u8,
    pub is_upgrade: bool,
    pub ratio: f32,
}

#[derive(Tsify, Serialize)]
pub struct TeleportView {
    pub from_x: f32,
    pub from_y: f32,
    pub to_x: f32,
    pub to_y: f32,
    pub progress: f32,
    pub valid: bool,
    pub zone_radius: f32,
}

#[derive(Tsify, Serialize)]
pub struct EnemyTeleportView {
    pub x: f32,
    pub y: f32,
    pub progress: f32,
    pub zone_radius: f32,
    pub color_id: u8,
}

#[derive(Tsify, Serialize)]
pub struct HitscanShotView {
    pub from_x: f32,
    pub from_y: f32,
    pub to_x: f32,
    pub to_y: f32,
    pub weapon_type: u8,
    pub splash_radius: f32,
}

#[derive(Tsify, Serialize)]
pub struct MeleeHitView {
    pub drone_id: u32,
    pub dir_rad: f32,
}

#[derive(Tsify, Serialize)]
pub struct LongPressView {
    pub x: f32,
    pub y: f32,
    pub progress: f32,
}

/// Единый пакет данных одного кадра рендера (`stage.ts` получает всё за 1 вызов WASM).
#[derive(Tsify, Serialize)]
#[tsify(into_wasm_abi)]
pub struct FrameView {
    pub anim_time: f32,
    pub grid_mode: u8,
    pub camera: CameraView,
    pub hover: Option<HoverSnapView>,
    pub base_overlays: Vec<BaseOverlayView>,
    pub buildings: Vec<BuildingView>,
    pub tool_badges: Vec<ToolBadgeView>,
    pub mode_toasts: Vec<ModeToastView>,
    pub drones: Vec<DroneView>,
    pub attractors: Vec<AttractorView>,
    pub crystals: Vec<CrystalView>,
    pub shields: Vec<ShieldView>,
    pub teleport: Option<TeleportView>,
    pub enemy_teleports: Vec<EnemyTeleportView>,
    pub vision_circles: Vec<f32>,
    pub squad_arc: Vec<f32>,
    pub base_arc: Vec<f32>,
    pub hitscan_shots: Vec<HitscanShotView>,
    pub melee_hits: Vec<MeleeHitView>,
    pub reward_bursts: Vec<RewardBurstView>,
    pub long_press: Option<LongPressView>,
    pub edge_zoom_side: i8,
    pub haptic_pulse: bool,
}

#[derive(Tsify, Serialize)]
pub struct MinimapPoint {
    pub x: f32,
    pub y: f32,
}

#[derive(Tsify, Serialize)]
pub struct MinimapAttractorView {
    pub x: f32,
    pub y: f32,
    pub ring: u8,
}

#[derive(Tsify, Serialize)]
#[tsify(into_wasm_abi)]
pub struct MinimapView {
    pub base_x: f32,
    pub base_y: f32,
    pub cam_x: f32,
    pub cam_y: f32,
    pub target: Option<(f32, f32)>,
    pub red_fog: Vec<MinimapPoint>,
    pub attractors: Vec<MinimapAttractorView>,
}
