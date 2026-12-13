//! Сборка DTO состояния DOM-HUD (`UiState`, карточка здания, цены стройки и `DBG`-метрики).
//! Вся расчётная логика HUD выполняется здесь в Rust — TypeScript только привязывает поля к DOM.

use serde::Serialize;
use stratio_core::building::{self, Building, BuildingKind};
use stratio_core::economy;
use stratio_core::movement;

use crate::net::NetSession;
use crate::tactics::{self, ClientState};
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
#[derive(Serialize)]
pub struct ToolCostView {
    pub energy: f32,
    pub essence: f32,
    pub can_afford: bool,
}

/// Контекстный блок карточки для выбранной Казармы.
#[derive(Serialize)]
pub struct BarracksCardView {
    pub paused: bool,
    pub drone_kind: u8,
    pub level: u8,
}

/// Контекстный блок карточки для выбранной Турели.
#[derive(Serialize)]
pub struct TurretCardView {
    pub mode: u8,
    pub level: u8,
}

/// Полная карточка выделенного здания (рассчитывается в Rust, в TS только `textContent`/`disabled`).
#[derive(Serialize)]
pub struct SelectedCardView {
    pub title: &'static str,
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
    pub can_sell: bool,
    pub sell_energy: f32,
    pub sell_essence: f32,
    pub barracks: Option<BarracksCardView>,
    pub turret: Option<TurretCardView>,
}

/// Полная сводка состояния HUD (читается в `hud/bridge.ts` одним вызовом раз в 120 мс).
#[derive(Serialize)]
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
    pub garrison_count: u32,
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
    pub game_over_text: Option<String>,
}

/// Собирает актуальный срез `UiState` из `ClientState`.
pub fn build_ui_state(s: &ClientState) -> UiState {
    let (squad_count, garrison_count) = tactics::count_my_drones(s);
    let (supply_used, supply_cap) = tactics::count_supply(s);
    let energy_cap = economy::energy_cap(&s.base, &s.balance);
    let energy_rate = economy::income_per_sec(&s.base, &s.balance);

    let hq_level = s.base.hq_level();
    let hq_slot = tactics::hq_slot();
    let hq_has_upgrade = building::can_upgrade(&s.base, hq_slot);
    let (hq_upgrade_energy, hq_upgrade_essence, hq_can_upgrade) = if hq_has_upgrade {
        let cost = economy::upgrade_cost(BuildingKind::Hq, hq_level + 1, &s.balance);
        (cost.energy, cost.essence, s.economy.can_afford(cost))
    } else {
        (0.0, 0.0, false)
    };

    let build_costs = BUILD_TOOL_KINDS
        .iter()
        .map(|&kind| {
            let cost = economy::build_cost(&s.base, kind, &s.balance);
            ToolCostView {
                energy: cost.energy,
                essence: cost.essence,
                can_afford: s.economy.can_afford(cost),
            }
        })
        .collect();

    let (teleport_cost, teleport_confirm_cost) = match s.mode {
        InteractionMode::TeleportConfirm { x, y } => {
            let c = movement::teleport_cost(&s.base, s.base_origin.0, s.base_origin.1, x, y, &s.balance);
            (c, Some(c))
        }
        InteractionMode::TeleportAim => {
            let c = s.last_cursor.map_or(0.0, |(sx, sy)| {
                let (wx, wy) = s.camera.screen_to_world(sx, sy);
                movement::teleport_cost(&s.base, s.base_origin.0, s.base_origin.1, wx, wy, &s.balance)
            });
            (c, None)
        }
        _ => (0.0, None),
    };

    let selected_card = s
        .mode
        .selected_slot()
        .and_then(|slot| s.base.buildings().get(&slot).map(|b| build_selected_card(s, slot, b)));

    let leaderboard_text = s
        .net
        .data
        .leaderboard
        .iter()
        .enumerate()
        .map(|(i, e)| format!("{}. {} — {} ({} уб.)", i + 1, e.nickname, e.score, e.kills))
        .collect::<Vec<_>>()
        .join("\n");

    let game_over_text = match &s.net.session {
        NetSession::GameOver(text) => Some(text.clone()),
        _ => None,
    };

    let other_buildings: usize = s.net.data.other_bases.iter().map(|b| b.buildings.len()).sum();
    let entities_count = (s.base.buildings().len() + other_buildings + s.net.data.drones.len()) as u32;

    UiState {
        context_is_drones: s.camera.is_drones(),
        drones_enabled: s.squad_target.is_some(),
        auto_reinforce: s.auto_reinforce,
        recall_enabled: squad_count > 0 || s.squad_target.is_some(),
        active_tool_code: s.mode.active_tool_code(),
        teleport_aim: s.mode.is_teleport_mode(),
        teleport_cost,
        teleport_confirm_cost,
        under_attack: s.net.data.under_attack,
        score: s.net.data.score,
        energy: s.economy.energy,
        energy_cap,
        energy_rate,
        essence: s.economy.essence,
        supply_used,
        supply_cap,
        squad_count,
        garrison_count,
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
        game_over_text,
    }
}

fn build_selected_card(
    s: &ClientState,
    slot: stratio_core::building::SlotId,
    b: &Building,
) -> SelectedCardView {
    let ratio = if b.max_hp > 0.0 { (b.hp / b.max_hp).clamp(0.0, 1.0) } else { 1.0 };
    let has_upgrade = building::can_upgrade(&s.base, slot);
    let (upgrade_energy, upgrade_essence, can_upgrade) = if has_upgrade {
        let cost = economy::upgrade_cost(b.kind, b.level + 1, &s.balance);
        (cost.energy, cost.essence, s.economy.can_afford(cost))
    } else {
        (0.0, 0.0, false)
    };

    let can_sell = b.kind != BuildingKind::Hq;
    let sell_energy = if can_sell {
        (b.energy_invested * s.balance.economy.sell_refund_ratio * ratio).floor()
    } else {
        0.0
    };
    let sell_essence = if can_sell {
        (b.essence_invested * s.balance.economy.essence_sell_refund_ratio * ratio).floor()
    } else {
        0.0
    };

    let barracks = b.barracks_info().map(|(paused, kind)| BarracksCardView {
        paused,
        drone_kind: kind.to_u8(),
        level: b.level,
    });
    let turret = b.turret_mode().map(|mode| TurretCardView {
        mode: mode.to_u8(),
        level: b.level,
    });

    SelectedCardView {
        title: building_title(b.kind),
        level: b.level,
        hp: b.hp,
        max_hp: b.max_hp,
        hp_ratio: ratio,
        has_upgrade,
        can_upgrade,
        upgrade_energy,
        upgrade_essence,
        can_repair: b.repair.is_none() && b.hp < b.max_hp && s.economy.energy > 0.0,
        is_repairing: b.repair.is_some(),
        can_sell,
        sell_energy,
        sell_essence,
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
