//! Боевая система ядра (`stratio-core::combat`): турели, приоритеты целей,
//! ручной фокус, снаряды, неуязвимость под щитом и гибель Ядра.
//!
//! Вся логика строго детерминирована и зависит только от `dt: f32` и `&BalanceConfig`.

use stratio_protocol::{
    BalanceConfig, BuildingKind, PlayerId, SlotAddr, hex::slot_center_local,
};

use crate::{
    economy,
    state::{GameOverEvent, PlayerBase, Projectile, World},
};

/// Устанавливает или сбрасывает ручной фокус турелей базы игрока `player_id`.
///
/// Нельзя поставить фокус на самого себя или на несуществующее здание — в таком
/// случае фокус просто сбрасывается в `None`.
pub fn set_base_focus(
    world: &mut World,
    player_id: PlayerId,
    target: Option<(PlayerId, SlotAddr)>,
) {
    let validated = target.filter(|&(target_player, target_addr)| {
        target_player != player_id
            && world
                .bases
                .iter()
                .find(|b| b.player_id == target_player)
                .is_some_and(|b| b.find_building(target_addr).is_some())
    });

    if let Some(base) = world.bases.iter_mut().find(|b| b.player_id == player_id) {
        base.focus_target = validated;
    }
}

/// Информация о выбранной для выстрела цели.
struct AimTarget {
    player_id: PlayerId,
    addr: SlotAddr,
    x: f32,
    y: f32,
    dist: f32,
}

/// Один боевой тик всех турелей на арене:
/// 1. Уменьшает `cooldown_left` у каждой турели.
/// 2. Если турель готова — ищет цель по приоритетам (фокус -> Ядро -> Турель -> любое здание).
/// 3. Списывает `shot_cost` Энергии (если не хватает — ждёт на нулевом кулдауне).
/// 4. Создаёт снаряд, летящий в центр целевого слота.
pub fn step_turrets(world: &mut World, dt: f32, cfg: &BalanceConfig) {
    debug_assert!(dt.is_finite() && dt >= 0.0);

    let mut spawned_projectiles: Vec<Projectile> = Vec::new();
    let base_count = world.bases.len();

    for base_idx in 0..base_count {
        let owner_id = world.bases[base_idx].player_id;
        let base_x = world.bases[base_idx].x;
        let base_y = world.bases[base_idx].y;
        let focus_target = world.bases[base_idx].focus_target;
        let building_count = world.bases[base_idx].buildings.len();

        for b_idx in 0..building_count {
            let b = world.bases[base_idx].buildings[b_idx];
            if b.kind != BuildingKind::Turret {
                continue;
            }
            let Some(lvl) = cfg.turret_level(b.level) else {
                continue;
            };
            if lvl.fire_rate <= 0.0 || lvl.range <= 0.0 {
                continue;
            }

            let next_cd = (b.cooldown_left - dt).max(0.0);
            world.bases[base_idx].buildings[b_idx].cooldown_left = next_cd;
            if next_cd > 0.0 {
                continue;
            }

            // Позиция турели в мировых координатах.
            let (lx, ly) = slot_center_local(b.addr, cfg.hex_size);
            let tx = base_x + lx;
            let ty = base_y + ly;

            let Some(aim) = pick_turret_target(
                &world.bases,
                owner_id,
                focus_target,
                tx,
                ty,
                lvl.range,
                cfg.hex_size,
            ) else {
                continue;
            };

            // Проверяем наличие Энергии на выстрел. Если не хватает — турель не стреляет
            // и остаётся с `cooldown_left = 0.0`, чтобы выстрелить сразу при появлении Энергии.
            let shot_cost = lvl.shot_cost.max(0.0);
            if world.bases[base_idx].energy < shot_cost {
                continue;
            }
            world.bases[base_idx].energy = (world.bases[base_idx].energy - shot_cost).max(0.0);
            world.bases[base_idx].buildings[b_idx].cooldown_left = 1.0 / lvl.fire_rate;

            let speed = lvl.projectile_speed.max(120.0);
            let flight_sec = (aim.dist / speed).clamp(0.02, 1.5);
            let vx = (aim.x - tx) / flight_sec;
            let vy = (aim.y - ty) / flight_sec;
            let damage = lvl.damage * cfg.turret_building_dmg_mult.max(0.1);

            debug_assert!(vx.is_finite() && vy.is_finite() && damage.is_finite() && damage >= 0.0);

            spawned_projectiles.push(Projectile {
                owner_id,
                x: tx,
                y: ty,
                vx,
                vy,
                target_player: aim.player_id,
                target_addr: aim.addr,
                target_x: aim.x,
                target_y: aim.y,
                damage,
                ttl: flight_sec,
            });
        }
    }

    world.projectiles.extend(spawned_projectiles);
}

/// Выбирает лучшую вражескую цель для турели в точке `(tx, ty)` в радиусе `range`.
///
/// Порядок приоритетов (берётся первый подошедший пункт):
/// 0. Ручной фокус базы (`focus_target`), если цель жива, без щита и в радиусе.
/// 1. Осадные цели без щита: сначала вражеское Ядро (`Core`), иначе ближайшая `Turret`.
/// 2. Любое оставшееся вражеское здание без щита (ближайшее).
fn pick_turret_target(
    bases: &[PlayerBase],
    owner_id: PlayerId,
    focus_target: Option<(PlayerId, SlotAddr)>,
    tx: f32,
    ty: f32,
    range: f32,
    hex_size: f32,
) -> Option<AimTarget> {
    let range_sq = range * range;

    // Приоритет 0: ручной фокус базы (ПКМ по вражескому зданию).
    if let Some((f_player, f_addr)) = focus_target
        && f_player != owner_id
        && let Some(enemy) = bases.iter().find(|b| b.player_id == f_player)
        && enemy.shield_sec <= 0.0
        && enemy.find_building(f_addr).is_some_and(|b| b.hp > 0.0)
    {
        let (lx, ly) = slot_center_local(f_addr, hex_size);
        let ex = enemy.x + lx;
        let ey = enemy.y + ly;
        let dx = ex - tx;
        let dy = ey - ty;
        let d2 = dx * dx + dy * dy;
        if d2 <= range_sq {
            return Some(AimTarget {
                player_id: f_player,
                addr: f_addr,
                x: ex,
                y: ey,
                dist: d2.sqrt().max(0.001),
            });
        }
    }

    // Приоритеты 1 и 2 в один проход по вражеским зданиям:
    // ранг `0` = Ядро, `1` = Турель, `2` = любое другое здание (Генератор и т.д.).
    let mut best_rank: u8 = u8::MAX;
    let mut best_d2: f32 = range_sq;
    let mut best: Option<(PlayerId, SlotAddr, f32, f32)> = None;

    for enemy in bases {
        // Свои базы и базы под стартовым щитом неуязвимости игнорируются.
        if enemy.player_id == owner_id || enemy.shield_sec > 0.0 {
            continue;
        }
        for b in &enemy.buildings {
            if b.hp <= 0.0 {
                continue;
            }
            let (lx, ly) = slot_center_local(b.addr, hex_size);
            let ex = enemy.x + lx;
            let ey = enemy.y + ly;
            let dx = ex - tx;
            let dy = ey - ty;
            let d2 = dx * dx + dy * dy;
            if d2 > range_sq {
                continue;
            }

            let rank = match b.kind {
                BuildingKind::Core => 0,
                BuildingKind::Turret => 1,
                BuildingKind::Generator => 2,
            };
            if rank < best_rank || (rank == best_rank && d2 < best_d2) {
                best_rank = rank;
                best_d2 = d2;
                best = Some((enemy.player_id, b.addr, ex, ey));
            }
        }
    }

    best.map(|(player_id, addr, x, y)| AimTarget {
        player_id,
        addr,
        x,
        y,
        dist: best_d2.sqrt().max(0.001),
    })
}

/// Продвигает все летящие снаряды на `dt` и применяет урон при достижении цели.
pub fn step_projectiles(world: &mut World, dt: f32, cfg: &BalanceConfig) {
    debug_assert!(dt.is_finite() && dt >= 0.0);
    if world.projectiles.is_empty() {
        return;
    }

    let mut impacts: Vec<(PlayerId, PlayerId, SlotAddr, f32)> = Vec::new();

    world.projectiles.retain_mut(|p| {
        p.ttl -= dt;
        if p.ttl > 0.0 {
            p.x += p.vx * dt;
            p.y += p.vy * dt;
            debug_assert!(p.x.is_finite() && p.y.is_finite());
            true
        } else {
            impacts.push((p.owner_id, p.target_player, p.target_addr, p.damage));
            false
        }
    });

    for (attacker_id, victim_id, addr, damage) in impacts {
        apply_building_damage(world, attacker_id, victim_id, addr, damage, cfg);
    }
}

/// Наносит урон конкретному зданию жертвы, обрабатывает его уничтожение,
/// автопереключение фокуса на Ядро врага, награды убийце и `GameOver` при гибели Ядра.
fn apply_building_damage(
    world: &mut World,
    attacker_id: PlayerId,
    victim_id: PlayerId,
    addr: SlotAddr,
    damage: f32,
    cfg: &BalanceConfig,
) {
    let Some(victim_idx) = world.bases.iter().position(|b| b.player_id == victim_id) else {
        return;
    };

    // База под стартовым щитом полностью неуязвима (даже если снаряд был выпущен раньше).
    if world.bases[victim_idx].shield_sec > 0.0 {
        return;
    }

    let Some(b_idx) = world.bases[victim_idx]
        .buildings
        .iter()
        .position(|b| b.addr == addr)
    else {
        return;
    };

    let b = &mut world.bases[victim_idx].buildings[b_idx];
    b.hp = (b.hp - damage).max(0.0);
    debug_assert!(b.hp.is_finite() && b.hp >= 0.0);

    if b.hp > 0.0 {
        return;
    }

    let destroyed = world.bases[victim_idx].buildings[b_idx];

    if destroyed.kind == BuildingKind::Core {
        // Гибель Ядра: удаляем всю базу жертвы, начисляем награду убийце и шлём `GameOver`.
        let final_score = world.bases[victim_idx].score;
        world.bases.remove(victim_idx);

        // Чистим снаряды, связанные с погибшей базой, и сбрасываем чужие фокусы на неё.
        world
            .projectiles
            .retain(|p| p.owner_id != victim_id && p.target_player != victim_id);
        for base in &mut world.bases {
            if base.focus_target.is_some_and(|(tp, _)| tp == victim_id) {
                base.focus_target = None;
            }
        }

        // Награда убийце (Энергия без обрезки по лимиту — может дать оверкап — плюс очки).
        if let Some(killer) = world.bases.iter_mut().find(|b| b.player_id == attacker_id) {
            killer.energy += cfg.hq_kill_energy_reward;
            killer.score = killer.score.saturating_add(cfg.hq_kill_score);
            debug_assert!(killer.energy.is_finite() && killer.energy >= 0.0);
        }

        world.game_over_events.push(GameOverEvent {
            victim_id,
            killer_id: Some(attacker_id),
            final_score,
        });
    } else {
        // Уничтожен обычный модуль: удаляем из раскладки и поднимаем `layout_version`.
        world.bases[victim_idx].buildings.remove(b_idx);
        world.bases[victim_idx].bump_layout_version();

        // Автопереключение фокуса: если кто-то фокусировал именно это здание,
        // автоматически переводим фокус на Ядро этого же врага.
        for base in &mut world.bases {
            if base.focus_target == Some((victim_id, addr)) {
                base.focus_target = Some((victim_id, SlotAddr::CORE));
            }
        }

        // Награда убийце Энергией за снос вражеского модуля.
        let reward =
            economy::invested_cost(destroyed.kind, destroyed.level, cfg) * cfg.building_kill_energy_ratio;
        if reward > 0.0
            && let Some(killer) = world.bases.iter_mut().find(|b| b.player_id == attacker_id)
        {
            killer.energy += reward;
            debug_assert!(killer.energy.is_finite() && killer.energy >= 0.0);
        }
    }
}
