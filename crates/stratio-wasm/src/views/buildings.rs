//! Сборка списка `BuildingView` (модули и руины своей и видимых чужих баз) для рендера кадра.

use stratio_core::arena;
use stratio_core::building;
use stratio_core::grid;
use stratio_types::{BuildingKind, SlotId};

use crate::smoothing;
use crate::state::ClientState;
use crate::tactics;
use crate::tools::EditTool;

use super::dto::{BuildingView, ToolBadgeView};
use super::{hp_ratio, slot_rhombus_code};

/// Унифицированный вход для сборки `BuildingView` как из своей `BaseGrid`, так и из чужого снапшота.
struct BuildingInput {
    owner_id: u32,
    origin: (f32, f32),
    slot: SlotId,
    kind: u8,
    level: u8,
    is_mine: bool,
    color_id: u8,
    is_selected: bool,
    hp_ratio: f32,
    turret_mode: u8,
    barracks_drone: u8,
    is_repairing: bool,
    hq_upgrade_ready: bool,
}

pub fn build_buildings(s: &ClientState) -> Vec<BuildingView> {
    let hex_size = s.balance.world.hex_size;
    let ruin_max = s.balance.buildings.ruin_sec.max(0.1);
    let origin = s.my_render_origin();
    let selected = s.mode.selected_slot();
    let my_pid = s.net.my_player_id().unwrap_or(0);
    let hq_slot = tactics::hq_slot();
    let hq_ready = building::check_base_action(
        &s.pred.base,
        &s.pred.economy,
        s.pred.is_teleporting(),
        building::BaseAction::Upgrade(hq_slot),
        &s.balance,
    )
    .is_ok_and(|preview| preview.affordable);

    let mut list = Vec::with_capacity(s.pred.base.buildings().len() + s.pred.base.ruins().len());

    for (&slot, b) in s.pred.base.buildings() {
        let barracks_drone = b.barracks_drone().map_or(0, |d| d.to_u8());
        list.push(make_building_view(
            s,
            BuildingInput {
                owner_id: my_pid,
                origin,
                slot,
                kind: b.kind.to_u8(),
                level: b.level,
                is_mine: true,
                color_id: 0,
                is_selected: selected == Some(slot),
                hp_ratio: hp_ratio(b.hp, b.max_hp),
                turret_mode: b.turret_mode().map_or(0, |m| m.to_u8()),
                barracks_drone,
                is_repairing: b.repair.is_some(),
                hq_upgrade_ready: b.kind == BuildingKind::Hq && hq_ready,
            },
        ));
    }
    for (&slot, &rem_sec) in s.pred.base.ruins() {
        list.push(ruin_view(origin, slot, hex_size, true, (rem_sec / ruin_max).clamp(0.0, 1.0)));
    }

    for other in &s.net.data.other_bases {
        let o_origin = s.smoother.base_pos(other.player_id, (other.x, other.y));
        for b in &other.buildings {
            list.push(make_building_view(
                s,
                BuildingInput {
                    owner_id: other.player_id,
                    origin: o_origin,
                    slot: b.slot,
                    kind: b.kind as u8,
                    level: b.level,
                    is_mine: false,
                    color_id: other.color_id,
                    is_selected: false,
                    hp_ratio: hp_ratio(b.hp, b.max_hp),
                    turret_mode: b.turret_mode as u8,
                    barracks_drone: b.barracks_drone as u8,
                    is_repairing: b.repair.is_some(),
                    hq_upgrade_ready: false,
                },
            ));
        }
        let elapsed = s.net.data.since_snapshot_sec;
        for r in &other.ruins {
            let rem = (r.remaining_sec - elapsed).max(0.0);
            if rem > 0.0 {
                list.push(ruin_view(o_origin, r.slot, hex_size, false, (rem / ruin_max).clamp(0.0, 1.0)));
            }
        }
    }
    list
}

/// Собирает подписи стоимости/возврата над своими зданиями при активном режиме `Upgrade`/`Sell`/`Repair`.
pub fn build_tool_badges(s: &ClientState) -> Vec<ToolBadgeView> {
    let Some(tool) = s.mode.edit_tool() else {
        return Vec::new();
    };
    if !matches!(tool, EditTool::Upgrade | EditTool::Sell | EditTool::Repair) {
        return Vec::new();
    }

    let hex_size = s.balance.world.hex_size;
    let origin = s.my_render_origin();
    let is_teleporting = s.pred.is_teleporting();
    let mut badges = Vec::new();

    for &slot in s.pred.base.buildings().keys() {
        let action = tool.to_base_action(slot);
        let Ok(preview) = building::check_base_action(
            &s.pred.base,
            &s.pred.economy,
            is_teleporting,
            action,
            &s.balance,
        ) else {
            continue;
        };
        let energy = preview.energy_delta.round() as i32;
        let essence = preview.essence_delta.round() as i32;
        if energy == 0 && essence == 0 {
            continue;
        }
        let (_, _, mid_x, mid_y) = slot_geometry(origin, slot, hex_size);
        badges.push(ToolBadgeView { x: mid_x, y: mid_y, energy, essence, affordable: preview.affordable });
    }
    badges
}

fn make_building_view(s: &ClientState, inp: BuildingInput) -> BuildingView {
    let hex_size = s.balance.world.hex_size;
    let key = smoothing::building_key(inp.owner_id, inp.slot);
    let (hit_flash, shake_x, shake_y) = s.smoother.building_hit(key);
    let (center_x, center_y, mid_x, mid_y) = slot_geometry(inp.origin, inp.slot, hex_size);
    BuildingView {
        kind: inp.kind,
        level: inp.level,
        is_mine: inp.is_mine,
        color_id: inp.color_id,
        is_selected: inp.is_selected,
        center_x,
        center_y,
        mid_x,
        mid_y,
        rhombus: slot_rhombus_code(inp.slot),
        hp_ratio: inp.hp_ratio,
        turret_mode: inp.turret_mode,
        turret_angle: s.smoother.turret_angle(key),
        barracks_drone: inp.barracks_drone,
        repair_progress: if inp.is_repairing { inp.hp_ratio.max(0.05) } else { -1.0 },
        hit_flash,
        shake_x,
        shake_y,
        hq_upgrade_ready: inp.hq_upgrade_ready,
        ..Default::default()
    }
}

fn ruin_view(
    origin: (f32, f32),
    slot: SlotId,
    hex_size: f32,
    is_mine: bool,
    ruin_ratio: f32,
) -> BuildingView {
    let (center_x, center_y, mid_x, mid_y) = slot_geometry(origin, slot, hex_size);
    BuildingView {
        level: 1,
        is_mine,
        is_ruin: true,
        center_x,
        center_y,
        mid_x,
        mid_y,
        rhombus: slot_rhombus_code(slot),
        hp_ratio: 1.0,
        repair_progress: -1.0,
        ruin_ratio,
        ..Default::default()
    }
}

/// Вычисляет `(center_x, center_y, mid_x, mid_y)` слота: для ромба `mid` — середина главной диагонали.
fn slot_geometry(origin: (f32, f32), slot: SlotId, hex_size: f32) -> (f32, f32, f32, f32) {
    let (cx, cy) = grid::axial_to_pixel(slot.coord(), hex_size);
    let (center_x, center_y) = (origin.0 + cx, origin.1 + cy);
    let (mid_x, mid_y) = arena::slot_world_pos(origin.0, origin.1, slot, hex_size);
    (center_x, center_y, mid_x, mid_y)
}
