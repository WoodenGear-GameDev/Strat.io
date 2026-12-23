//! Единый слой приказов базы (`BaseMotion::Order`) и отряда дронов (`SquadOrder`),
//! проверки видимости (`Anti-MapHack`), автовозврата в гарнизон и ретаргета (Слой 7).

use std::collections::BTreeMap;

use crate::arena;
use crate::config::BalanceConfig;
use crate::grid;
use crate::movement;
use crate::types::{ActionError};
use stratio_types::{BuildingKind, OrderTarget, SlotId, StaticTargetRef, TargetSlot};
use crate::vision;
use crate::world::{BaseMotion, DroneState, DronesState, PlayerBase, SquadOrder, WorldState};

/// Единая Anti-MapHack проверка существования и видимости статичной цели `StaticTargetRef`.
/// Аттракторы глобально видны поверх тумана войны; кристаллы проверяются с учётом `crystal.radius`.
/// При `allow_shielded = false` здания под щитом отклоняются (используется для приказов базы).
fn resolve_focus_target(
    world: &WorldState,
    base: &PlayerBase,
    target_ref: StaticTargetRef,
    allow_shielded: bool,
    balance: &BalanceConfig,
) -> Option<(f32, f32)> {
    let pad = balance.world.server_fog_pad;
    let hex_size = balance.world.hex_size;

    match target_ref {
        StaticTargetRef::Building(ts) => {
            if ts.owner_id == base.id {
                return None;
            }
            let tb = world.bases.get(&ts.owner_id)?;
            if !tb.grid.has_building(ts.slot) {
                return None;
            }
            if !allow_shielded && tb.combat.has_shield() {
                return None;
            }
            let (wx, wy) = arena::slot_world_pos(tb.x, tb.y, ts.slot, hex_size);
            let vision = vision::collect_player_vision(
                base.id,
                base.x,
                base.y,
                &base.grid,
                &world.drones.items,
                balance,
            );
            vision::is_point_visible(wx, wy, &vision, pad).then_some((wx, wy))
        }
        StaticTargetRef::Attractor(id) => world
            .attractors
            .items
            .iter()
            .find(|a| a.id == id && a.hp > 0.0)
            .map(|a| (a.x, a.y)),
        StaticTargetRef::Crystal(id) => {
            let c = world.crystals.items.iter().find(|c| c.id == id && c.hp > 0.0)?;
            let vision = vision::collect_player_vision(
                base.id,
                base.x,
                base.y,
                &base.grid,
                &world.drones.items,
                balance,
            );
            vision::is_circle_visible(c.x, c.y, c.radius + pad, &vision).then_some((c.x, c.y))
        }
    }
}

/// Зажимает точку приказа отряда в радиус арены.
/// Если точка попадает на открытый гекс своей базы, возвращает `None` (отзыв домой).
fn normalize_squad_point(
    base: &PlayerBase,
    x: f32,
    y: f32,
    balance: &BalanceConfig,
) -> Option<(f32, f32)> {
    let (cx, cy) = arena::clamp_to_radius(x, y, balance.world.map_radius);
    let coord = grid::pixel_to_axial(cx - base.x, cy - base.y, balance.world.hex_size);
    if base.grid.open_hexes().contains(&coord) {
        None
    } else {
        Some((cx, cy))
    }
}

/// Возвращает `true`, если у игрока есть хотя бы 1 Казарма или хотя бы 1 живой свой дрон.
fn has_drone_capability(base: &PlayerBase, drones: &DronesState) -> bool {
    base.grid.count_kind(BuildingKind::Barracks) > 0
        || drones.items.iter().any(|d| d.owner_id == base.id)
}

/// Выдаёт приказ отряду дронов (`Point` внутри открытого гекса своей базы отзывает домой).
pub(crate) fn issue_squad_order(
    world: &mut WorldState,
    player_id: u32,
    target: OrderTarget,
    balance: &BalanceConfig,
) -> Result<(), ActionError> {
    let base = world.bases.get(&player_id).ok_or(ActionError::InvalidSlot)?;
    if !has_drone_capability(base, &world.drones) {
        return Err(ActionError::InvalidSlot);
    }
    let (target, last_x, last_y) = match target {
        OrderTarget::Point { x, y } => {
            if !x.is_finite() || !y.is_finite() {
                return Err(ActionError::InvalidSlot);
            }
            match normalize_squad_point(base, x, y, balance) {
                None => {
                    recall_squad_home(&mut world.drones, &mut world.bases, player_id);
                    return Ok(());
                }
                Some((cx, cy)) => (OrderTarget::Point { x: cx, y: cy }, cx, cy),
            }
        }
        OrderTarget::Focus(target_ref) => {
            let (lx, ly) = resolve_focus_target(world, base, target_ref, true, balance)
                .ok_or(ActionError::InvalidSlot)?;
            (OrderTarget::Focus(target_ref), lx, ly)
        }
    };

    for d in &mut world.drones.items {
        if d.owner_id == player_id {
            d.state = DroneState::Squad;
            d.point_ready = false;
        }
    }
    if let Some(base) = world.bases.get_mut(&player_id) {
        base.squad.order = SquadOrder::Active {
            target,
            last_x,
            last_y,
        };
    }
    Ok(())
}

/// Выдаёт единый приказ базе (движение к `Point`, фокус на `Focus`, или сброс в `Idle`).
pub(crate) fn issue_base_order(
    world: &mut WorldState,
    player_id: u32,
    order: Option<OrderTarget>,
    balance: &BalanceConfig,
) -> Result<(), ActionError> {
    let Some(base) = world.bases.get(&player_id) else {
        return Err(ActionError::InvalidSlot);
    };
    if base.motion.is_teleporting() {
        return Ok(());
    }

    let next_motion = match order {
        None => BaseMotion::Idle,
        Some(OrderTarget::Point { x, y }) => {
            if !x.is_finite() || !y.is_finite() {
                return Err(ActionError::InvalidSlot);
            }
            let (cx, cy) = movement::clamp_base_target(
                x,
                y,
                base.grid.hq_level(),
                base.grid.welzl(),
                balance,
            );
            BaseMotion::Order {
                target: OrderTarget::Point { x: cx, y: cy },
                last_x: cx,
                last_y: cy,
            }
        }
        Some(OrderTarget::Focus(target_ref)) => {
            let (lx, ly) = resolve_focus_target(world, base, target_ref, false, balance)
                .ok_or(ActionError::InvalidSlot)?;
            BaseMotion::Order {
                target: OrderTarget::Focus(target_ref),
                last_x: lx,
                last_y: ly,
            }
        }
    };

    if let Some(base_mut) = world.bases.get_mut(&player_id) {
        base_mut.motion = next_motion;
    }
    Ok(())
}

/// Отзывает всех дронов игрока обратно в гарнизон и сбрасывает приказ отряда.
pub(crate) fn recall_squad_home(
    drones: &mut DronesState,
    bases: &mut BTreeMap<u32, PlayerBase>,
    player_id: u32,
) {
    if let Some(base) = bases.get_mut(&player_id) {
        base.squad.order = SquadOrder::None;
    }
    for d in &mut drones.items {
        if d.owner_id == player_id {
            d.state = DroneState::Garrison;
            d.point_ready = false;
        }
    }
}

/// Единый ретаргет приказов базы и отряда при исчезновении слота (`Some(slot)`) или всей базы (`None`).
pub(crate) fn retarget_building_attackers(
    bases: &mut BTreeMap<u32, PlayerBase>,
    victim_id: u32,
    slot_filter: Option<SlotId>,
    next_slot: Option<SlotId>,
    fallback_xy: Option<(f32, f32)>,
) {
    let matches_slot = |slot: SlotId| slot_filter.is_none_or(|target| target == slot);

    for base in bases.values_mut() {
        if let BaseMotion::Order {
            target: OrderTarget::Focus(StaticTargetRef::Building(ts)),
            last_x,
            last_y,
        } = base.motion
            && ts.owner_id == victim_id
            && matches_slot(ts.slot)
        {
            base.motion = match next_slot {
                Some(ns) => {
                    let (lx, ly) = fallback_xy.unwrap_or((last_x, last_y));
                    BaseMotion::Order {
                        target: OrderTarget::Focus(StaticTargetRef::Building(TargetSlot {
                            owner_id: victim_id,
                            slot: ns,
                        })),
                        last_x: lx,
                        last_y: ly,
                    }
                }
                None => BaseMotion::Idle,
            };
        }

        if let SquadOrder::Active {
            target: OrderTarget::Focus(StaticTargetRef::Building(ts)),
            last_x,
            last_y,
        } = base.squad.order
            && ts.owner_id == victim_id
            && matches_slot(ts.slot)
        {
            let (fx, fy) = fallback_xy.unwrap_or((last_x, last_y));
            let new_target = match next_slot {
                Some(ns) => OrderTarget::Focus(StaticTargetRef::Building(TargetSlot {
                    owner_id: victim_id,
                    slot: ns,
                })),
                None => OrderTarget::Point { x: fx, y: fy },
            };
            base.squad.order = SquadOrder::Active {
                target: new_target,
                last_x: fx,
                last_y: fy,
            };
        }
    }
}

/// Переводит приказы, нацеленные на разрушенный Аттрактор/кристалл, в `Point(x, y)` (для отряда) или `Idle` (для базы).
pub(crate) fn on_static_destroyed(
    bases: &mut BTreeMap<u32, PlayerBase>,
    target_ref: StaticTargetRef,
    x: f32,
    y: f32,
) {
    for base in bases.values_mut() {
        if let BaseMotion::Order {
            target: OrderTarget::Focus(cur),
            ..
        } = base.motion
            && cur == target_ref
        {
            base.motion = BaseMotion::Idle;
        }
        if let SquadOrder::Active {
            target: OrderTarget::Focus(cur),
            ..
        } = base.squad.order
            && cur == target_ref
        {
            base.squad.order = SquadOrder::Active {
                target: OrderTarget::Point { x, y },
                last_x: x,
                last_y: y,
            };
        }
    }
}

/// Единый проход согласования инвариантов приказов базы и отряда в конце тика:
/// обновляет `last_x, last_y`, деградирует скрытые/защищённые щитом цели,
/// повторно зажимает точки, отзывает пустые/недопустимые отряды и выравнивает дронов.
pub(crate) fn reconcile_orders(world: &mut WorldState, balance: &BalanceConfig) {
    let mut motion_updates: Vec<(u32, BaseMotion)> = Vec::new();
    let mut squad_updates: Vec<(u32, SquadOrder)> = Vec::new();
    let mut recall_ids: Vec<u32> = Vec::new();

    for (&player_id, base) in &world.bases {
        match base.motion {
            BaseMotion::Order {
                target: OrderTarget::Focus(target_ref),
                last_x,
                last_y,
            } => {
                let next = match resolve_focus_target(world, base, target_ref, false, balance) {
                    Some((nx, ny)) => BaseMotion::Order {
                        target: OrderTarget::Focus(target_ref),
                        last_x: nx,
                        last_y: ny,
                    },
                    None => {
                        let (cx, cy) = movement::clamp_base_target(
                            last_x,
                            last_y,
                            base.grid.hq_level(),
                            base.grid.welzl(),
                            balance,
                        );
                        BaseMotion::Order {
                            target: OrderTarget::Point { x: cx, y: cy },
                            last_x: cx,
                            last_y: cy,
                        }
                    }
                };
                motion_updates.push((player_id, next));
            }
            BaseMotion::Order {
                target: OrderTarget::Point { x, y },
                ..
            } => {
                let (cx, cy) = movement::clamp_base_target(
                    x,
                    y,
                    base.grid.hq_level(),
                    base.grid.welzl(),
                    balance,
                );
                if (cx - x).abs() > 1e-3 || (cy - y).abs() > 1e-3 {
                    motion_updates.push((
                        player_id,
                        BaseMotion::Order {
                            target: OrderTarget::Point { x: cx, y: cy },
                            last_x: cx,
                            last_y: cy,
                        },
                    ));
                }
            }
            _ => {}
        }

        if let SquadOrder::Active {
            target,
            last_x,
            last_y,
        } = base.squad.order
        {
            if !has_drone_capability(base, &world.drones) {
                recall_ids.push(player_id);
            } else if !base.squad.auto_reinforce
                && !world
                    .drones
                    .items
                    .iter()
                    .any(|d| d.owner_id == player_id && d.state.is_squad())
            {
                squad_updates.push((player_id, SquadOrder::None));
            } else {
                match target {
                    OrderTarget::Focus(target_ref) => {
                        match resolve_focus_target(world, base, target_ref, true, balance) {
                            Some((nx, ny)) => squad_updates.push((
                                player_id,
                                SquadOrder::Active {
                                    target: OrderTarget::Focus(target_ref),
                                    last_x: nx,
                                    last_y: ny,
                                },
                            )),
                            None => match normalize_squad_point(base, last_x, last_y, balance) {
                                Some((cx, cy)) => squad_updates.push((
                                    player_id,
                                    SquadOrder::Active {
                                        target: OrderTarget::Point { x: cx, y: cy },
                                        last_x: cx,
                                        last_y: cy,
                                    },
                                )),
                                None => recall_ids.push(player_id),
                            },
                        }
                    }
                    OrderTarget::Point { x, y } => {
                        match normalize_squad_point(base, x, y, balance) {
                            None => recall_ids.push(player_id),
                            Some((cx, cy)) => {
                                if (cx - x).abs() > 1e-3 || (cy - y).abs() > 1e-3 {
                                    squad_updates.push((
                                        player_id,
                                        SquadOrder::Active {
                                            target: OrderTarget::Point { x: cx, y: cy },
                                            last_x: cx,
                                            last_y: cy,
                                        },
                                    ));
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    for (id, motion) in motion_updates {
        if let Some(base) = world.bases.get_mut(&id) {
            base.motion = motion;
        }
    }
    for (id, order) in squad_updates {
        if let Some(base) = world.bases.get_mut(&id) {
            base.squad.order = order;
        }
    }
    for id in recall_ids {
        recall_squad_home(&mut world.drones, &mut world.bases, id);
    }
    for d in &mut world.drones.items {
        if d.state.is_squad()
            && world
                .bases
                .get(&d.owner_id)
                .is_none_or(|b| !b.squad.order.is_active())
        {
            d.state = DroneState::Garrison;
            d.point_ready = false;
        }
    }
}
