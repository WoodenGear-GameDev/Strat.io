//! Сборка DTO состояния DOM-HUD (`UiState`, карточка здания, цены стройки и `DBG`-метрики)
//! с автогенерацией TypeScript-интерфейсов через `tsify-next`.
//! Все формулы цен, возвратов и ремонта переиспользуются напрямую из `stratio_core::building`.

use serde::Serialize;
use stratio_core::building::{self, BaseAction, Building};
use stratio_core::movement;
use stratio_types::{BuildingKind, SlotId};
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
    pub can_afford: bool,
}

/// Контекстный блок карточки для выбранной Казармы.
#[derive(Tsify, Serialize)]
pub struct BarracksCardView {
    pub drone_kind: u8,
    /// Сколько типов дронов открыто (`1..=3`: Рейдер / Стрелок / Титан).
    pub unlocked_drones: u8,
}

/// Контекстный блок карточки для выбранной Турели.
#[derive(Tsify, Serialize)]
pub struct TurretCardView {
    pub mode: u8,
    /// Сколько режимов Турели открыто (`1..=3`: Автопушка / Плазма / Осадная).
    pub unlocked_modes: u8,
}

/// Полная карточка выделенного здания (рассчитывается в Rust, в TS только `textContent`/`disabled`).
#[derive(Tsify, Serialize)]
pub struct SelectedCardView {
    pub title: String,
    pub level: u8,
    pub hp: f32,
    pub max_hp: f32,
    pub hp_ratio: f32,
    pub has_upgrade: bool,
    pub can_upgrade: bool,
    pub upgrade_energy: f32,
    pub upgrade_essence: f32,
    pub can_repair: bool,
    pub is_repairing: bool,
    pub has_sell: bool,
    pub can_sell: bool,
    pub sell_energy: f32,
    pub sell_essence: f32,
    pub barracks: Option<BarracksCardView>,
    pub turret: Option<TurretCardView>,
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
    pub selected_card: Option<SelectedCardView>,
    pub toast_text: Option<String>,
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
            let cost = building::build_cost(&s.pred.base, kind, &s.balance);
            ToolCostView {
                energy: cost.energy,
                essence: cost.essence,
                can_afford: !is_teleporting && s.pred.economy.can_afford(cost),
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

    let selected_card = s
        .mode
        .selected_slot()
        .and_then(|slot| s.pred.base.buildings().get(&slot).map(|b| build_selected_card(s, slot, b)));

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
        drones_enabled: true,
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
        selected_card,
        toast_text: s.toast.as_ref().map(|(msg, _)| msg.clone()),
        rtt_ms: s.net.rtt_ms.map_or(-1, |ms| ms as i32),
        fps: s.fps.round() as u32,
        server_tps: s.net.data.server_tps,
        server_tick: s.net.data.server_tick,
        entities_count,
        leaderboard_text,
        game_over,
    }
}

fn build_selected_card(s: &ClientState, slot: SlotId, b: &Building) -> SelectedCardView {
    let ratio = if b.max_hp > 0.0 { (b.hp / b.max_hp).clamp(0.0, 1.0) } else { 1.0 };
    let is_teleporting = s.pred.is_teleporting();
    let has_upgrade = building::can_upgrade(&s.pred.base, slot);
    let (upgrade_energy, upgrade_essence, can_upgrade) = match building::check_base_action(
        &s.pred.base,
        &s.pred.economy,
        is_teleporting,
        BaseAction::Upgrade(slot),
        &s.balance,
    ) {
        Ok(preview) => (-preview.energy_delta, -preview.essence_delta, preview.affordable),
        Err(_) => (0.0, 0.0, false),
    };

    let has_sell = b.kind != BuildingKind::Hq;
    let sell_preview = building::check_base_action(
        &s.pred.base,
        &s.pred.economy,
        is_teleporting,
        BaseAction::Sell(slot),
        &s.balance,
    );
    let can_sell = sell_preview.is_ok_and(|p| p.affordable);
    let (sell_energy, sell_essence) = match sell_preview {
        Ok(preview) => (preview.energy_delta, preview.essence_delta),
        Err(_) => (0.0, 0.0),
    };
    let can_repair = building::check_base_action(
        &s.pred.base,
        &s.pred.economy,
        is_teleporting,
        BaseAction::Repair(slot),
        &s.balance,
    )
    .is_ok_and(|preview| preview.affordable);

    let barracks = b.barracks_drone().map(|kind| BarracksCardView {
        drone_kind: kind.to_u8(),
        unlocked_drones: b.level.min(3),
    });
    let turret = b.turret_mode().map(|mode| TurretCardView {
        mode: mode.to_u8(),
        unlocked_modes: b.level.min(3),
    });

    SelectedCardView {
        title: building_title(b.kind).to_string(),
        level: b.level,
        hp: b.hp,
        max_hp: b.max_hp,
        hp_ratio: ratio,
        has_upgrade,
        can_upgrade,
        upgrade_energy,
        upgrade_essence,
        can_repair,
        is_repairing: b.repair.is_some(),
        has_sell,
        can_sell,
        sell_energy: sell_energy.floor(),
        sell_essence: sell_essence.floor(),
        barracks,
        turret,
    }
}

fn building_title(kind: BuildingKind) -> &'static str {
    match kind {
        BuildingKind::Hq => "Ядро",
        BuildingKind::Generator => "Генератор",
        BuildingKind::Turret => "Турель",
        BuildingKind::Barracks => "Казарма",
        BuildingKind::Node => "Узел",
        BuildingKind::Engine => "Движок",
    }
}
