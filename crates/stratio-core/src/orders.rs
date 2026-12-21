//! Единый слой приказов базы (`BaseMotion::Order`) и отряда дронов (`SquadOrder`),
//! проверки видимости (`Anti-MapHack`), автовозврата в гарнизон и ретаргета (Слой 7).

use std::collections::BTreeMap;

use crate::arena;
use crate::config::BalanceConfig;
use crate::movement;
use crate::types::{ActionError};
use stratio_types::{OrderTarget, SlotId, StaticTargetRef, TargetSlot};
use crate::vision;
use crate::world::{
    Attractor, BaseMotion, Crystal, Drone, DroneState, DronesState, PlayerBase, SquadOrder,
    WorldState,
};

/// Разрешает актуальные мировые координаты цели `OrderTarget`, если сущность ещё жива.
pub(crate) fn resolve_target_pos(
    bases: &BTreeMap<u32, PlayerBase>,
    attractors: &[Attractor],
    crystals: &[Crystal],
    target: OrderTarget,
    hex_size: f32,
) -> Option<(f32, f32)> {
    match target {
        OrderTarget::Point { x, y } => Some((x, y)),
        OrderTarget::Focus(StaticTargetRef::Building(ts)) => bases
            .get(&ts.owner_id)
            .filter(|tb| tb.grid.has_building(ts.slot))
            .map(|tb| arena::slot_world_pos(tb.x, tb.y, ts.slot, hex_size)),
        OrderTarget::Focus(StaticTargetRef::Attractor(id)) => attractors
            .iter()
            .find(|a| a.id == id && a.hp > 0.0)
            .map(|a| (a.x, a.y)),
        OrderTarget::Focus(StaticTargetRef::Crystal(id)) => crystals
            .iter()
            .find(|c| c.id == id && c.hp > 0.0)
            .map(|c| (c.x, c.y)),
    }
}

/// Anti-MapHack проверка существования и видимости статичной цели `StaticTargetRef`.
/// Аттракторы глобально видны поверх тумана войны; кристаллы проверяются с учётом `crystal.radius`.
pub(crate) fn ensure_target_visible(
    world: &WorldState,
    player_id: u32,
    target: StaticTargetRef,
    balance: &BalanceConfig,
) -> Result<(f32, f32), ActionError> {
    let attacker = world.bases.get(&player_id).ok_or(ActionError::InvalidSlot)?;
    let pad = balance.world.server_fog_pad;

    match target {
        StaticTargetRef::Building(ts) => {
            if ts.owner_id == player_id {
                return Err(ActionError::InvalidSlot);
            }
            let tb = world.bases.get(&ts.owner_id).ok_or(ActionError::InvalidSlot)?;
            if !tb.grid.has_building(ts.slot) {
                return Err(ActionError::InvalidSlot);
            }
            let (wx, wy) = arena::slot_world_pos(tb.x, tb.y, ts.slot, balance.world.hex_size);
            let vision_areas = vision::collect_player_vision(
                attacker.id,
                attacker.x,
                attacker.y,
                &attacker.grid,
                &world.drones.items,
                balance,
            );
            if !vision::is_point_visible(wx, wy, &vision_areas, pad) {
                return Err(ActionError::InvalidSlot);
            }
            Ok((wx, wy))
        }
        StaticTargetRef::Attractor(id) => {
            let attr = world
                .attractors
                .items
                .iter()
                .find(|a| a.id == id && a.hp > 0.0)
                .ok_or(ActionError::InvalidSlot)?;
            Ok((attr.x, attr.y))
        }
        StaticTargetRef::Crystal(id) => {
            let crystal = world
                .crystals
                .items
                .iter()
                .find(|c| c.id == id && c.hp > 0.0)
                .ok_or(ActionError::InvalidSlot)?;
            let vision_areas = vision::collect_player_vision(
                attacker.id,
                attacker.x,
                attacker.y,
                &attacker.grid,
                &world.drones.items,
                balance,
            );
            if !vision::is_circle_visible(crystal.x, crystal.y, crystal.radius + pad, &vision_areas) {
                return Err(ActionError::InvalidSlot);
            }
            Ok((crystal.x, crystal.y))
        }
    }
}

/// Выдаёт приказ отряду дронов (`Point` внутри `R_dock` отзывает домой).
pub(crate) fn issue_squad_order(
    world: &mut WorldState,
    player_id: u32,
    target: OrderTarget,
    balance: &BalanceConfig,
) -> Result<(), ActionError> {
    let (last_x, last_y) = match target {
        OrderTarget::Point { x, y } => {
            if !x.is_finite() || !y.is_finite() {
                return Err(ActionError::InvalidSlot);
            }
            let base = world.bases.get(&player_id).ok_or(ActionError::InvalidSlot)?;
            let welzl = base.grid.welzl();
            let r_dock = arena::dock_radius(welzl.radius, balance);
            if (x - (base.x + welzl.x)).hypot(y - (base.y + welzl.y)) <= r_dock {
                recall_squad_home(&mut world.drones, &mut world.bases, player_id);
                return Ok(());
            }
            (x, y)
        }
        OrderTarget::Focus(target_ref) => ensure_target_visible(world, player_id, target_ref, balance)?,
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
            if let StaticTargetRef::Building(ts) = target_ref
                && world
                    .bases
                    .get(&ts.owner_id)
                    .is_some_and(|tb| tb.combat.has_shield())
            {
                return Err(ActionError::InvalidSlot);
            }
            let (lx, ly) = ensure_target_visible(world, player_id, target_ref, balance)?;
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

/// Автовозврат `Squad -> Garrison`, если и цель приказа, и сам дрон находятся внутри `R_dock`.
pub(crate) fn step_dock_auto_return(
    bases: &BTreeMap<u32, PlayerBase>,
    drones: &mut [Drone],
    attractors: &[Attractor],
    crystals: &[Crystal],
    balance: &BalanceConfig,
) {
    let hex_size = balance.world.hex_size;
    for d in drones.iter_mut() {
        if d.hp <= 0.0 || !d.state.is_squad() {
            continue;
        }
        let Some(base) = bases.get(&d.owner_id) else {
            continue;
        };
        let Some(target) = base.squad.order.target() else {
            d.state = DroneState::Garrison;
            d.point_ready = false;
            continue;
        };
        let Some((tx, ty)) = resolve_target_pos(bases, attractors, crystals, target, hex_size) else {
            continue;
        };
        let welzl = base.grid.welzl();
        let (wcx, wcy) = (base.x + welzl.x, base.y + welzl.y);
        let r_dock = arena::dock_radius(welzl.radius, balance);
        if (tx - wcx).hypot(ty - wcy) <= r_dock && (d.x - wcx).hypot(d.y - wcy) <= r_dock {
            d.state = DroneState::Garrison;
            d.point_ready = false;
        }
    }
}

/// Автосброс пустого отряда в конце тика (если `auto_reinforce == false` и в отряде `0` живых дронов).
pub(crate) fn clear_empty_squad_orders(
    drones: &DronesState,
    bases: &mut BTreeMap<u32, PlayerBase>,
) {
    for base in bases.values_mut() {
        if !base.squad.order.is_active() || base.squad.auto_reinforce {
            continue;
        }
        let has_squad = drones
            .items
            .iter()
            .any(|d| d.owner_id == base.id && d.state.is_squad());
        if !has_squad {
            base.squad.order = SquadOrder::None;
        }
    }
}

/// Обновляет `last_x, last_y` для видимых целей и деградирует скрытые/исчезнувшие в `Point(last_x, last_y)`.
pub(crate) fn degrade_hidden_orders(world: &mut WorldState, balance: &BalanceConfig) {
    let pad = balance.world.server_fog_pad;
    let hex_size = balance.world.hex_size;
    let mut squad_updates: Vec<(u32, SquadOrder)> = Vec::new();
    let mut motion_updates: Vec<(u32, BaseMotion)> = Vec::new();

    for (&player_id, base) in &world.bases {
        if let SquadOrder::Active {
            target: OrderTarget::Focus(target_ref),
            last_x,
            last_y,
        } = base.squad.order
        {
            let next = check_focus_visibility(world, base, target_ref, pad, hex_size, balance);
            let order = match next {
                Some((nx, ny)) => SquadOrder::Active {
                    target: OrderTarget::Focus(target_ref),
                    last_x: nx,
                    last_y: ny,
                },
                None => SquadOrder::Active {
                    target: OrderTarget::Point {
                        x: last_x,
                        y: last_y,
                    },
                    last_x,
                    last_y,
                },
            };
            squad_updates.push((player_id, order));
        }

        if let BaseMotion::Order {
            target: OrderTarget::Focus(target_ref),
            last_x,
            last_y,
        } = base.motion
        {
            let next = check_focus_visibility(world, base, target_ref, pad, hex_size, balance);
            let motion = match next {
                Some((nx, ny)) => BaseMotion::Order {
                    target: OrderTarget::Focus(target_ref),
                    last_x: nx,
                    last_y: ny,
                },
                None => BaseMotion::Order {
                    target: OrderTarget::Point {
                        x: last_x,
                        y: last_y,
                    },
                    last_x,
                    last_y,
                },
            };
            motion_updates.push((player_id, motion));
        }
    }

    for (id, order) in squad_updates {
        if let Some(base) = world.bases.get_mut(&id) {
            base.squad.order = order;
        }
    }
    for (id, motion) in motion_updates {
        if let Some(base) = world.bases.get_mut(&id) {
            base.motion = motion;
        }
    }
}

fn check_focus_visibility(
    world: &WorldState,
    base: &PlayerBase,
    target_ref: StaticTargetRef,
    pad: f32,
    hex_size: f32,
    balance: &BalanceConfig,
) -> Option<(f32, f32)> {
    match target_ref {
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
        StaticTargetRef::Building(ts) => {
            let tb = world.bases.get(&ts.owner_id)?;
            if !tb.grid.has_building(ts.slot) {
                return None;
            }
            let (tx, ty) = arena::slot_world_pos(tb.x, tb.y, ts.slot, hex_size);
            let vision = vision::collect_player_vision(
                base.id,
                base.x,
                base.y,
                &base.grid,
                &world.drones.items,
                balance,
            );
            vision::is_point_visible(tx, ty, &vision, pad).then_some((tx, ty))
        }
    }
}
