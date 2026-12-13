//! Фиксированный цикл игровой комнаты `20` Гц (`50` мс) поверх `WorldState`.
//! Опирается на docs/network_and_meta.md §1 и docs/architecture.md §9.

use std::collections::HashMap;
use std::time::Duration;

use stratio_core::BalanceConfig;
use stratio_core::building::{self, BuildingKind, SlotId};
use stratio_core::drone::{DroneKind, DroneRole, SquadTarget};
use stratio_core::grid::{self, AxialCoord, Rhombus};
use stratio_core::world::{PlayerBase, WorldState};
use stratio_protocol::{
    BaseSnapshot, BuildingSnapshot, ClientMsg, DroneSnapshot, ErrorCode, NetBuildingKind,
    NetDroneKind, NetDroneRole, NetSlot, RepairSnapshot, RuinSnapshot, ServerMsg, WorldSnapshot,
};
use tokio::sync::{mpsc, oneshot};

use crate::outbound::{self, ClientReceiver, ClientSender};

/// Шаг фиксированного тика сервера: `50` мс (`20` Гц).
const TICK_DT_SEC: f32 = 0.05;
const TICK_INTERVAL: Duration = Duration::from_millis(50);
/// Буфер входящих событий комнаты от всех WS-сессий.
const ROOM_EVENTS_CAP: usize = 512;

/// События, которые WS-сессии отправляют в единый цикл комнаты `20` Гц.
pub enum RoomEvent {
    /// Запрос на вход игрока после проверки `Join`.
    Join {
        nickname: String,
        reply: oneshot::Sender<Result<(u32, ClientReceiver), ErrorCode>>,
    },
    /// Игровое действие от уже вошедшего игрока (`Build`, `Upgrade`, `Repair`, `Sell`, `Ping`).
    ClientPacket { player_id: u32, msg: ClientMsg },
    /// Закрытие WebSocket — в MVP база сразу удаляется с арены.
    Disconnect { player_id: u32 },
}

/// Запускает фоновую задачу цикла `20` Гц для комнаты `room_id = 0`
/// и возвращает отправитель `mpsc::Sender<RoomEvent>` для WS-хендлеров.
pub fn spawn_room_loop(balance: BalanceConfig) -> mpsc::Sender<RoomEvent> {
    let (tx, rx) = mpsc::channel(ROOM_EVENTS_CAP);
    tokio::spawn(run_room_loop(balance, rx));
    tx
}

/// Основной цикл комнаты: принимает события от игроков и каждые `50` мс рассылает `Snapshot`.
async fn run_room_loop(balance: BalanceConfig, mut rx: mpsc::Receiver<RoomEvent>) {
    let mut world = WorldState::new(&balance);
    let mut clients: HashMap<u32, ClientSender> = HashMap::new();
    let mut ticker = tokio::time::interval(TICK_INTERVAL);
    ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        tokio::select! {
            _ = ticker.tick() => {
                world.step_tick(TICK_DT_SEC, &balance);
                broadcast_snapshots(&world, &clients, &balance);
            }
            Some(event) = rx.recv() => {
                handle_event(event, &mut world, &mut clients, &balance);
            }
            else => break,
        }
    }
}

/// Обрабатывает одно событие от WS-сессии (вход, игровая команда, пинг, выход).
fn handle_event(
    event: RoomEvent,
    world: &mut WorldState,
    clients: &mut HashMap<u32, ClientSender>,
    balance: &BalanceConfig,
) {
    match event {
        RoomEvent::Join { nickname, reply } => {
            let Some(player_id) = world.add_player(nickname, balance) else {
                let _ = reply.send(Err(ErrorCode::RoomFull));
                return;
            };
            let (sender, receiver) = outbound::channel();
            clients.insert(player_id, sender);
            let _ = reply.send(Ok((player_id, receiver)));
        }
        RoomEvent::ClientPacket { player_id, msg } => {
            handle_client_msg(player_id, msg, world, clients, balance);
        }
        RoomEvent::Disconnect { player_id } => {
            world.remove_player(player_id);
            clients.remove(&player_id);
        }
    }
}

/// Применяет пакет клиента к базе игрока и при ошибке отправляет `ActionError`.
fn handle_client_msg(
    player_id: u32,
    msg: ClientMsg,
    world: &mut WorldState,
    clients: &HashMap<u32, ClientSender>,
    balance: &BalanceConfig,
) {
    let Some(sender) = clients.get(&player_id) else {
        return;
    };

    if let ClientMsg::Ping { client_ts_ms } = msg {
        let pong = ServerMsg::Pong {
            client_ts_ms,
            server_tick: world.tick(),
        };
        if let Ok(bytes) = stratio_protocol::encode_server(&pong) {
            sender.send_control(bytes);
        }
        return;
    }

    // Приказы отряду дронов не используют `seq` предикта стройки и выполняются сразу.
    match msg {
        ClientMsg::SquadOrderPoint { x, y } => {
            if x.is_finite() && y.is_finite() {
                world.order_squad_point(player_id, x, y, balance);
            }
            return;
        }
        ClientMsg::SquadSetAutoReinforce { enabled } => {
            world.set_auto_reinforce(player_id, enabled);
            return;
        }
        ClientMsg::SquadRecallHome => {
            world.recall_squad_home(player_id);
            return;
        }
        _ => {}
    }

    let Some(base) = world.base_mut(player_id) else {
        return;
    };

    let (seq, result) = match msg {
        ClientMsg::Build { seq, slot, kind } => {
            let res = apply_build(base, slot, kind, balance);
            (seq, res)
        }
        ClientMsg::Upgrade { seq, slot } => {
            let res = apply_upgrade(base, slot, balance);
            (seq, res)
        }
        ClientMsg::Repair { seq, slot } => {
            let res = apply_repair(base, slot, balance);
            (seq, res)
        }
        ClientMsg::Sell { seq, slot } => {
            let res = apply_sell(base, slot, balance);
            (seq, res)
        }
        ClientMsg::SetBarracksMode {
            seq,
            slot,
            paused,
            drone_kind,
        } => {
            let res = apply_barracks_mode(base, slot, paused, drone_kind, balance);
            (seq, res)
        }
        ClientMsg::Join { .. }
        | ClientMsg::Ping { .. }
        | ClientMsg::SquadOrderPoint { .. }
        | ClientMsg::SquadSetAutoReinforce { .. }
        | ClientMsg::SquadRecallHome => return,
    };

    base.last_ack_seq = base.last_ack_seq.max(seq);
    if let Err(code) = result {
        let err = ServerMsg::ActionError { seq, code };
        if let Ok(bytes) = stratio_protocol::encode_server(&err) {
            sender.send_control(bytes);
        }
    }
}

/// Применяет постройку с разделением причины отказа (`InvalidSlot` vs `NotEnoughResources`).
fn apply_build(
    base: &mut PlayerBase,
    slot: NetSlot,
    kind: NetBuildingKind,
    balance: &BalanceConfig,
) -> Result<(), ErrorCode> {
    let slot = decode_slot(slot).ok_or(ErrorCode::InvalidSlot)?;
    let kind = decode_kind(kind);
    if !building::can_place(&base.grid, slot, kind) {
        return Err(ErrorCode::InvalidSlot);
    }
    if building::build(&mut base.grid, &mut base.economy, slot, kind, balance) {
        Ok(())
    } else {
        Err(ErrorCode::NotEnoughResources)
    }
}

/// Применяет апгрейд с разделением причины отказа (`InvalidSlot` vs `NotEnoughResources`).
fn apply_upgrade(
    base: &mut PlayerBase,
    slot: NetSlot,
    balance: &BalanceConfig,
) -> Result<(), ErrorCode> {
    let slot = decode_slot(slot).ok_or(ErrorCode::InvalidSlot)?;
    if !building::can_upgrade(&base.grid, slot) {
        return Err(ErrorCode::InvalidSlot);
    }
    if building::upgrade(&mut base.grid, &mut base.economy, slot, balance) {
        Ok(())
    } else {
        Err(ErrorCode::NotEnoughResources)
    }
}

/// Применяет запуск ремонта с разделением причины отказа (`InvalidSlot` vs `NotEnoughResources`).
fn apply_repair(
    base: &mut PlayerBase,
    slot: NetSlot,
    balance: &BalanceConfig,
) -> Result<(), ErrorCode> {
    let slot = decode_slot(slot).ok_or(ErrorCode::InvalidSlot)?;
    let needs_repair = base
        .grid
        .buildings()
        .get(&slot)
        .is_some_and(|b| b.repair.is_none() && b.hp < b.max_hp);
    if !needs_repair {
        return Err(ErrorCode::InvalidSlot);
    }
    if building::start_repair(&mut base.grid, &mut base.economy, slot, balance) {
        Ok(())
    } else {
        Err(ErrorCode::NotEnoughResources)
    }
}

/// Применяет добровольную продажу модуля.
fn apply_sell(
    base: &mut PlayerBase,
    slot: NetSlot,
    balance: &BalanceConfig,
) -> Result<(), ErrorCode> {
    let slot = decode_slot(slot).ok_or(ErrorCode::InvalidSlot)?;
    if building::sell(&mut base.grid, &mut base.economy, slot, balance) {
        Ok(())
    } else {
        Err(ErrorCode::InvalidSlot)
    }
}

/// Применяет смену режима Казармы (пауза + тип дрона с проверкой уровня Казармы).
fn apply_barracks_mode(
    base: &mut PlayerBase,
    slot: NetSlot,
    paused: bool,
    drone_kind: NetDroneKind,
    balance: &BalanceConfig,
) -> Result<(), ErrorCode> {
    let slot = decode_slot(slot).ok_or(ErrorCode::InvalidSlot)?;
    let kind = decode_drone_kind(drone_kind);
    if building::set_barracks_mode(&mut base.grid, slot, paused, kind, balance) {
        Ok(())
    } else {
        Err(ErrorCode::InvalidSlot)
    }
}

/// Собирает снимки всех баз и рассылает каждому игроку персональный `WorldSnapshot`.
fn broadcast_snapshots(
    world: &WorldState,
    clients: &HashMap<u32, ClientSender>,
    balance: &BalanceConfig,
) {
    if clients.is_empty() {
        return;
    }

    let hex_size = balance.world.hex_size;
    let base_snapshots: Vec<BaseSnapshot> = world
        .bases()
        .values()
        .map(|base| build_base_snapshot(base, hex_size))
        .collect();
    let drone_snapshots: Vec<DroneSnapshot> = world
        .drones()
        .iter()
        .map(|d| {
            let color_id = world.bases().get(&d.owner_id).map_or(0, |b| b.color_id);
            DroneSnapshot {
                id: d.id,
                owner_id: d.owner_id,
                color_id,
                kind: encode_drone_kind(d.kind),
                role: encode_drone_role(d.role),
                x: d.x,
                y: d.y,
                hp: d.hp,
                max_hp: d.max_hp,
            }
        })
        .collect();

    for (&player_id, sender) in clients {
        let Some(my_base) = world.bases().get(&player_id) else {
            continue;
        };
        let squad_target = match my_base.squad_target {
            SquadTarget::None => None,
            SquadTarget::Point { x, y } => Some((x, y)),
        };
        let snap = ServerMsg::Snapshot(WorldSnapshot {
            tick: world.tick(),
            last_ack_seq: my_base.last_ack_seq,
            energy: my_base.economy.energy,
            essence: my_base.economy.essence,
            auto_reinforce: my_base.auto_reinforce,
            squad_target,
            bases: base_snapshots.clone(),
            drones: drone_snapshots.clone(),
        });
        if let Ok(bytes) = stratio_protocol::encode_server(&snap) {
            sender.send_snapshot(bytes);
        }
    }
}

/// Переводит одну живую базу `PlayerBase` в сетевой `BaseSnapshot`.
fn build_base_snapshot(base: &PlayerBase, hex_size: f32) -> BaseSnapshot {
    let welzl = grid::open_hexes_enclosing_circle(base.grid.open_hexes(), hex_size);
    let buildings = base
        .grid
        .buildings()
        .iter()
        .map(|(&slot, b)| BuildingSnapshot {
            slot: encode_slot(slot),
            kind: encode_kind(b.kind),
            level: b.level,
            hp: b.hp,
            max_hp: b.max_hp,
            energy_invested: b.energy_invested,
            essence_invested: b.essence_invested,
            repair: b.repair.map(|r| RepairSnapshot {
                remaining_hp: r.remaining_hp,
                hp_per_sec: r.hp_per_sec,
            }),
            barracks_paused: b.barracks_paused,
            barracks_drone: encode_drone_kind(b.barracks_drone),
        })
        .collect();
    let ruins = base
        .grid
        .ruins()
        .iter()
        .map(|(&slot, &remaining_sec)| RuinSnapshot {
            slot: encode_slot(slot),
            remaining_sec,
        })
        .collect();

    BaseSnapshot {
        player_id: base.id,
        nickname: base.nickname.clone(),
        color_id: base.color_id,
        x: base.x,
        y: base.y,
        welzl_x: welzl.x,
        welzl_y: welzl.y,
        welzl_radius: welzl.radius,
        buildings,
        ruins,
    }
}

fn encode_slot(slot: SlotId) -> NetSlot {
    match slot {
        SlotId::Full(c) => NetSlot::Full { q: c.q, r: c.r },
        SlotId::Rhombus(c, r) => NetSlot::Rhombus {
            q: c.q,
            r: c.r,
            sector: r as u8,
        },
    }
}

fn decode_slot(slot: NetSlot) -> Option<SlotId> {
    match slot {
        NetSlot::Full { q, r } => Some(SlotId::Full(AxialCoord { q, r })),
        NetSlot::Rhombus { q, r, sector } => {
            Rhombus::from_index(sector).map(|rh| SlotId::Rhombus(AxialCoord { q, r }, rh))
        }
    }
}

fn encode_kind(kind: BuildingKind) -> NetBuildingKind {
    match kind {
        BuildingKind::Hq => NetBuildingKind::Hq,
        BuildingKind::Generator => NetBuildingKind::Generator,
        BuildingKind::Turret => NetBuildingKind::Turret,
        BuildingKind::Barracks => NetBuildingKind::Barracks,
        BuildingKind::Node => NetBuildingKind::Node,
        BuildingKind::Engine => NetBuildingKind::Engine,
    }
}

fn decode_kind(kind: NetBuildingKind) -> BuildingKind {
    match kind {
        NetBuildingKind::Hq => BuildingKind::Hq,
        NetBuildingKind::Generator => BuildingKind::Generator,
        NetBuildingKind::Turret => BuildingKind::Turret,
        NetBuildingKind::Barracks => BuildingKind::Barracks,
        NetBuildingKind::Node => BuildingKind::Node,
        NetBuildingKind::Engine => BuildingKind::Engine,
    }
}

fn encode_drone_kind(kind: DroneKind) -> NetDroneKind {
    match kind {
        DroneKind::Raider => NetDroneKind::Raider,
        DroneKind::Shooter => NetDroneKind::Shooter,
        DroneKind::Titan => NetDroneKind::Titan,
    }
}

fn decode_drone_kind(kind: NetDroneKind) -> DroneKind {
    match kind {
        NetDroneKind::Raider => DroneKind::Raider,
        NetDroneKind::Shooter => DroneKind::Shooter,
        NetDroneKind::Titan => DroneKind::Titan,
    }
}

fn encode_drone_role(role: DroneRole) -> NetDroneRole {
    match role {
        DroneRole::Garrison => NetDroneRole::Garrison,
        DroneRole::Squad => NetDroneRole::Squad,
    }
}
