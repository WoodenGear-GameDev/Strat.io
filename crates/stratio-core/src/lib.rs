//! Чистое детерминированное игровое ядро Stratio (`stratio-core`).
//!
//! Зависит строго от `stratio-protocol`. Не использует сеть, файлы, системные часы
//! и недетерминированный RNG — время передаётся только параметром `dt: f32`.

pub mod combat;
pub mod economy;
pub mod grid;
pub mod state;

pub use grid::PlacementError;
pub use state::{Building, GameOverEvent, PlayerBase, Projectile, World};

use stratio_protocol::{
    BalanceConfig, BaseSnap, BuildingHpSnap, ClientMsg, PlayerId, ProjectileSnap, SelfState,
    ServerMsg,
};

impl World {
    /// Создаёт пустую игровую комнату.
    pub fn new() -> Self {
        Self {
            tick: 0,
            next_player_id: 1,
            bases: Vec::new(),
            projectiles: Vec::new(),
            game_over_events: Vec::new(),
        }
    }

    /// Спавнит базу нового игрока в Кольце 1 с детерминированным разбросом
    /// по золотому углу (без RNG) и возвращает выданный `PlayerId`.
    ///
    /// В Этапе 1 (до появления Движков и Телепорта) базы ставятся на компактном кольце
    /// вокруг центра (`1.6 * zone_radius ≈ 152 px`), чтобы зоны не пересекались,
    /// но соседние базы могли перестреливаться Автопушками.
    pub fn spawn_player(&mut self, cfg: &BalanceConfig) -> PlayerId {
        let player_id = self.next_player_id;
        self.next_player_id = self.next_player_id.wrapping_add(1).max(1);

        let idx = player_id as f32;
        let angle = idx * 2.399_963_1;
        let radius = (cfg.core.zone_radius * 1.6).min(cfg.spawn_max_radius);
        let max_r = (cfg.arena_radius - cfg.core.zone_radius).max(0.0);
        let (x, y) = clamp_to_circle(angle.cos() * radius, angle.sin() * radius, max_r);

        debug_assert!(x.is_finite() && y.is_finite());

        self.bases.push(PlayerBase::new_at(player_id, x, y, cfg));
        player_id
    }

    /// Удаляет базу игрока из комнаты (при отключении) и очищает связанные снаряды/фокусы.
    pub fn remove_player(&mut self, player_id: PlayerId) {
        self.bases.retain(|b| b.player_id != player_id);
        self.projectiles
            .retain(|p| p.owner_id != player_id && p.target_player != player_id);
        for base in &mut self.bases {
            if base.focus_target.is_some_and(|(tp, _)| tp == player_id) {
                base.focus_target = None;
            }
        }
    }

    /// Применяет клиентскую команду к базе игрока `player_id`.
    ///
    /// Даже если команда отклонена правилами (не хватило Энергии или занят слот),
    /// `last_ack_seq` всё равно обновляется — так клиент узнаёт, что сервер уже
    /// обработал этот `seq`, и может сверять/убирать локального призрака.
    pub fn apply_command(
        &mut self,
        player_id: PlayerId,
        msg: &ClientMsg,
        cfg: &BalanceConfig,
    ) {
        if let ClientMsg::SetBaseFocus { target } = *msg {
            combat::set_base_focus(self, player_id, target);
            return;
        }

        let Some(base) = self.bases.iter_mut().find(|b| b.player_id == player_id) else {
            return;
        };

        match *msg {
            ClientMsg::Build { seq, kind, addr } => {
                let _ = economy::try_build(base, kind, addr, cfg);
                base.last_ack_seq = seq;
            }
            ClientMsg::Upgrade { seq, addr } => {
                let _ = economy::try_upgrade(base, addr, cfg);
                base.last_ack_seq = seq;
            }
            ClientMsg::Repair { seq, addr } => {
                let _ = economy::try_toggle_repair(base, addr);
                base.last_ack_seq = seq;
            }
            ClientMsg::Sell { seq, addr } => {
                let _ = economy::try_sell(base, addr, cfg);
                base.last_ack_seq = seq;
            }
            ClientMsg::SetBaseFocus { .. } | ClientMsg::Join { .. } | ClientMsg::Ping { .. } => {}
        }
    }

    /// Продвигает симуляцию мира на один фиксированный тик `dt` (в секундах).
    pub fn step(&mut self, dt: f32, cfg: &BalanceConfig) {
        debug_assert!(dt.is_finite() && dt >= 0.0);
        self.tick = self.tick.wrapping_add(1);

        let max_r_sq = cfg.arena_radius * cfg.arena_radius + 1.0;

        for base in &mut self.bases {
            // Обратный отсчёт стартового щита неуязвимости.
            if base.shield_sec > 0.0 {
                base.shield_sec = (base.shield_sec - dt).max(0.0);
            }

            // Экономический тик: пассивный доход (с паузой при оверкапе) и ремонт.
            economy::tick_economy(base, dt, cfg);

            debug_assert!(base.x.is_finite() && base.y.is_finite());
            debug_assert!(base.x * base.x + base.y * base.y <= max_r_sq);
            debug_assert!(base.shield_sec.is_finite() && base.shield_sec >= 0.0);
        }

        // Боевой тик: стрельба турелей и полёт/попадания снарядов.
        combat::step_turrets(self, dt, cfg);
        combat::step_projectiles(self, dt, cfg);
    }

    /// Текущий номер тика симуляции.
    pub fn tick(&self) -> u32 {
        self.tick
    }

    /// Срез всех активных баз (для трекинга версий `BaseLayout` на сервере).
    pub fn bases(&self) -> &[PlayerBase] {
        &self.bases
    }

    /// Формирует `SelfState` (Энергия, лимит, доход, флаг оверкапа) для указанного игрока.
    pub fn self_state(&self, player_id: PlayerId, cfg: &BalanceConfig) -> Option<SelfState> {
        let base = self.bases.iter().find(|b| b.player_id == player_id)?;
        let energy_cap = economy::compute_energy_cap(&base.buildings, cfg);
        let income_per_sec = economy::compute_income_per_sec(&base.buildings, cfg);
        Some(SelfState {
            energy: base.energy,
            energy_cap,
            income_per_sec,
            is_overcap: base.energy > energy_cap + 1e-3,
            score: base.score,
            focus_target: base.focus_target,
        })
    }

    /// Собирает срез всех летящих снарядов для `ServerMsg::Snapshot`.
    pub fn projectiles_snap(&self) -> Vec<ProjectileSnap> {
        self.projectiles
            .iter()
            .map(|p| ProjectileSnap {
                owner_id: p.owner_id,
                x: p.x,
                y: p.y,
                vx: p.vx,
                vy: p.vy,
            })
            .collect()
    }

    /// Забирает накопленные за тик события гибели Ядер (`GameOverEvent`).
    pub fn take_game_over_events(&mut self) -> Vec<GameOverEvent> {
        std::mem::take(&mut self.game_over_events)
    }

    /// Собирает компактные срезы позиций и щитов всех баз для `ServerMsg::Snapshot`.
    pub fn base_snaps(&self) -> Vec<BaseSnap> {
        self.bases
            .iter()
            .map(|b| BaseSnap {
                player_id: b.player_id,
                x: b.x,
                y: b.y,
                shield_sec: b.shield_sec,
                layout_version: b.layout_version,
            })
            .collect()
    }

    /// Собирает обновления HP только для повреждённых или чинящихся зданий.
    ///
    /// Когда все здания целые, возвращает пустой `Vec`, экономя трафик `20 Гц`.
    pub fn hp_updates(&self) -> Vec<BuildingHpSnap> {
        let mut updates = Vec::new();
        for base in &self.bases {
            for b in &base.buildings {
                if b.repairing || b.hp < b.max_hp {
                    updates.push(BuildingHpSnap {
                        player_id: base.player_id,
                        addr: b.addr,
                        hp: b.hp,
                        repairing: b.repairing,
                    });
                }
            }
        }
        updates
    }

    /// Собирает событийное сообщение `ServerMsg::BaseLayout` для конкретной базы.
    pub fn base_layout(&self, player_id: PlayerId) -> Option<ServerMsg> {
        let base = self.bases.iter().find(|b| b.player_id == player_id)?;
        let buildings = base
            .buildings
            .iter()
            .copied()
            .map(Building::to_layout_item)
            .collect();
        Some(ServerMsg::BaseLayout {
            player_id: base.player_id,
            layout_version: base.layout_version,
            buildings,
        })
    }

    /// Возвращает последний подтверждённый `seq` команд игрока.
    pub fn last_ack_seq(&self, player_id: PlayerId) -> u32 {
        self.bases
            .iter()
            .find(|b| b.player_id == player_id)
            .map_or(0, |b| b.last_ack_seq)
    }
}

impl Default for World {
    fn default() -> Self {
        Self::new()
    }
}

/// Удерживает точку `(x, y)` внутри круга радиуса `max_radius`.
fn clamp_to_circle(x: f32, y: f32, max_radius: f32) -> (f32, f32) {
    let dist_sq = x * x + y * y;
    let max_sq = max_radius * max_radius;
    if dist_sq > max_sq && dist_sq > 0.0 {
        let scale = max_radius / dist_sq.sqrt();
        (x * scale, y * scale)
    } else {
        (x, y)
    }
}
