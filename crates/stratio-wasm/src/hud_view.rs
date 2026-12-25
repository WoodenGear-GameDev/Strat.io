//! Сборка DTO состояния DOM-HUD (`UiState`, цены стройки, подсказки открытий и `DBG`-метрики)
//! с автогенерацией TypeScript-интерфейсов через `tsify-next`.
//! Все формулы цен, возвратов и ремонта переиспользуются напрямую из `stratio_core::building`.

use serde::Serialize;
use stratio_core::building::{self, BaseAction};
use stratio_core::movement;
use stratio_types::BuildingKind;
use tsify_next::Tsify;

use crate::net::NetSession;
use crate::state::ClientState;
use crate::tactics;
use crate::tools::InteractionMode;

/// Порядок 5 кнопок стройки (`1..=5`), совпадающий с `EditTool::to_code` (`0..=4`).
const BUILD_TOOL_KINDS: [BuildingKind; 5] = [
    BuildingKind::Generator,
    BuildingKind::Turret,
    BuildingKind::Barracks,
    BuildingKind::Node,
    BuildingKind::Engine,
];

/// Стоимость и доступность одной кнопки стройки (учитывает `1.45^N` для Узлов и Движков).
#[derive(Tsify, Serialize)]
pub struct ToolCostView {
    pub energy: f32,
    pub essence: f32,
    pub required_hq_level: u8,
    pub unlocked: bool,
    pub can_afford: bool,
}

/// Структурированные итоги матча для экрана Game Over (без строкового парсинга в TS).
#[derive(Tsify, Serialize)]
pub struct GameOverView {
    pub killer: String,
    pub score: u32,
    pub survival_sec: u32,
    pub kills: u32,
    pub buildings_destroyed: u32,
}

/// Полная сводка состояния HUD (читается в `hud/bridge.ts` одним вызовом раз в 120 мс).
#[derive(Tsify, Serialize)]
#[tsify(into_wasm_abi)]
pub struct UiState {
    pub context_is_drones: bool,
    pub drones_enabled: bool,
    pub auto_reinforce: bool,
    pub recall_enabled: bool,
    pub active_tool_code: i8,
    pub teleport_aim: bool,
    pub teleport_cost: f32,
    pub teleport_confirm_cost: Option<f32>,
    pub under_attack: bool,
    pub score: u32,
    pub energy: f32,
    pub energy_cap: f32,
    pub energy_rate: f32,
    pub essence: f32,
    pub supply_used: u32,
    pub supply_cap: u32,
    pub squad_count: u32,
    pub hq_level: u8,
    pub hq_has_upgrade: bool,
    pub hq_can_upgrade: bool,
    pub hq_upgrade_energy: f32,
    pub hq_upgrade_essence: f32,
    pub build_costs: Vec<ToolCostView>,
    pub toast_text: Option<String>,
    pub unlock_hint_text: Option<String>,
    pub unlock_hint_warp: bool,
    pub rtt_ms: i32,
    pub fps: u32,
    pub server_tps: f32,
    pub server_tick: u32,
    pub entities_count: u32,
    pub leaderboard_text: String,
    pub game_over: Option<GameOverView>,
}

/// Собирает актуальный срез `UiState` из `ClientState`.
pub fn build_ui_state(s: &ClientState) -> UiState {
    let squad_count = tactics::count_squad_drones(s);
    let (supply_used, supply_cap) = tactics::count_supply(s);
    let energy_cap = building::energy_cap(&s.pred.base, &s.balance);
    let energy_rate = building::income_per_sec(&s.pred.base, &s.balance);
    let is_teleporting = s.pred.is_teleporting();

    let hq_level = s.pred.base.hq_level();
    let hq_slot = tactics::hq_slot();
    let (hq_has_upgrade, hq_upgrade_energy, hq_upgrade_essence, hq_can_upgrade) =
        match building::check_base_action(
            &s.pred.base,
            &s.pred.economy,
            is_teleporting,
            BaseAction::Upgrade(hq_slot),
            &s.balance,
        ) {
            Ok(preview) => (true, -preview.energy_delta, -preview.essence_delta, preview.affordable),
            Err(_) => (building::can_upgrade(&s.pred.base, hq_slot), 0.0, 0.0, false),
        };

    let build_costs = BUILD_TOOL_KINDS
        .iter()
        .map(|&kind| {
            let status = building::check_build_tool(
                &s.pred.base,
                &s.pred.economy,
                is_teleporting,
                kind,
                &s.balance,
            );
            ToolCostView {
                energy: status.cost.energy,
                essence: status.cost.essence,
                required_hq_level: status.required_hq_level,
                unlocked: status.unlocked,
                can_afford: status.can_afford,
            }
        })
        .collect();

    let (teleport_cost, teleport_confirm_cost) = match s.mode {
        InteractionMode::TeleportConfirm { x, y, .. } => {
            let c = movement::teleport_cost(
                &s.pred.base,
                s.pred.base_origin.0,
                s.pred.base_origin.1,
                x,
                y,
                &s.balance,
            );
            (c, Some(c))
        }
        InteractionMode::TeleportAim => {
            let c = s.last_cursor.map_or(0.0, |(sx, sy)| {
                let (wx, wy) = s.camera.screen_to_world(sx, sy);
                movement::teleport_cost(
                    &s.pred.base,
                    s.pred.base_origin.0,
                    s.pred.base_origin.1,
                    wx,
                    wy,
                    &s.balance,
                )
            });
            (c, None)
        }
        _ => (0.0, None),
    };

    let leaderboard_text = s
        .net
        .data
        .leaderboard
        .iter()
        .enumerate()
        .map(|(i, e)| format!("{}. {} — {} ({} уб.)", i + 1, e.nickname, e.score, e.kills))
        .collect::<Vec<_>>()
        .join("\n");

    let game_over = match &s.net.session {
        NetSession::GameOver(data) => Some(GameOverView {
            killer: data.killer.clone(),
            score: data.score,
            survival_sec: data.survival_sec,
            kills: data.kills,
            buildings_destroyed: data.buildings_destroyed,
        }),
        _ => None,
    };

    let other_buildings: usize = s.net.data.other_bases.iter().map(|b| b.buildings.len()).sum();
    let entities_count = (s.pred.base.buildings().len() + other_buildings + s.net.data.drones.len()) as u32;

    UiState {
        context_is_drones: s.camera.is_drones(),
        drones_enabled: tactics::has_drone_capability(s),
        auto_reinforce: s.pred.auto_reinforce,
        recall_enabled: squad_count > 0 || s.pred.squad_target.is_some(),
        active_tool_code: s.mode.active_tool_code(),
        teleport_aim: s.mode.is_teleport_mode(),
        teleport_cost,
        teleport_confirm_cost,
        under_attack: s.net.data.under_attack,
        score: s.net.data.score,
        energy: s.pred.economy.energy(),
        energy_cap,
        energy_rate,
        essence: s.pred.economy.essence(),
        supply_used,
        supply_cap,
        squad_count,
        hq_level,
        hq_has_upgrade,
        hq_can_upgrade,
        hq_upgrade_energy,
        hq_upgrade_essence,
        build_costs,
        toast_text: s.toast.as_ref().map(|(msg, _)| msg.clone()),
        unlock_hint_text: s.unlock_hint.as_ref().map(|hint| hint.text.clone()),
        unlock_hint_warp: s.unlock_hint.as_ref().is_some_and(|hint| hint.is_warp),
        rtt_ms: s.net.rtt_ms.map_or(-1, |ms| ms as i32),
        fps: s.fps.round() as u32,
        server_tps: s.net.data.server_tps,
        server_tick: s.net.data.server_tick,
        entities_count,
        leaderboard_text,
        game_over,
    }
}
