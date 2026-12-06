//! Адаптивный буфер интерполяции снапшотов (`stratio-wasm::interp`).
//!
//! Сервер шлёт `Snapshot` с частотой `20 Гц` (раз в `50 мс`), а браузер рисует
//! `60+ Гц` (каждые `16 мс`). Кроме того, при пинге и джиттере пакеты приходят
//! неравномерно. Этот модуль хранит несколько последних снапшотов, оценивает
//! джиттер сети и плавно интерполирует позиции и щиты баз в прошлом на `render_time`.

use std::collections::VecDeque;

use stratio_protocol::{BaseSnap, NetConfig};

/// Один принятый снапшот баз вместе с локальным временем его прихода в браузер.
struct TimedSnapshot {
    recv_ms: f64,
    bases: Vec<BaseSnap>,
}

/// Кольцевой буфер снапшотов с экспоненциальной оценкой джиттера сети.
pub struct SnapshotBuffer {
    snapshots: VecDeque<TimedSnapshot>,
    /// Локальная метка времени прихода предыдущего снапшота (для расчёта джиттера).
    last_recv_ms: Option<f64>,
    /// Сглаженное отклонение интервалов между пакетами от ожидаемого `tick_ms`.
    jitter_ms: f64,
}

impl SnapshotBuffer {
    pub fn new(capacity: usize) -> Self {
        Self {
            snapshots: VecDeque::with_capacity(capacity),
            last_recv_ms: None,
            jitter_ms: 0.0,
        }
    }

    /// Полностью очищает историю (вызывается при переподключении WebSocket).
    pub fn clear(&mut self) {
        self.snapshots.clear();
        self.last_recv_ms = None;
        self.jitter_ms = 0.0;
    }

    /// Добавляет новый снапшот и обновляет экспоненциальную оценку джиттера (EMA).
    ///
    /// Если пакеты приходят ровно каждые `50 мс`, `dev ≈ 0`, и задержка интерполяции
    /// держится на минимуме. Если сеть «дёргает» пакеты (`20 мс`, затем `80 мс`),
    /// `jitter_ms` растёт и буфер автоматически расширяет запас плавности.
    pub fn push(&mut self, recv_ms: f64, bases: Vec<BaseSnap>, tick_ms: f64, net: &NetConfig) {
        if let Some(prev_ms) = self.last_recv_ms {
            let delta = (recv_ms - prev_ms).max(0.0);
            let dev = (delta - tick_ms).abs();
            let alpha = net.jitter_ema_alpha;
            self.jitter_ms = self.jitter_ms * (1.0 - alpha) + dev * alpha;
        }
        self.last_recv_ms = Some(recv_ms);

        if self.snapshots.len() >= net.max_snapshot_history {
            self.snapshots.pop_front();
        }
        self.snapshots.push_back(TimedSnapshot { recv_ms, bases });
    }

    /// Возвращает позицию указанной базы из самого свежего снапшота
    /// (используется для хит-теста кликов и центровки камеры без задержки интерполяции).
    pub fn latest_base_pos(&self, player_id: u32) -> Option<(f32, f32)> {
        let newest = self.snapshots.back()?;
        let base = newest.bases.iter().find(|b| b.player_id == player_id)?;
        Some((base.x, base.y))
    }

    /// Возвращает оставшееся время щита указанной базы из последнего снапшота.
    pub fn latest_base_shield(&self, player_id: u32) -> f32 {
        let Some(newest) = self.snapshots.back() else {
            return 0.0;
        };
        newest
            .bases
            .iter()
            .find(|b| b.player_id == player_id)
            .map_or(0.0, |b| b.shield_sec)
    }

    /// Возвращает срез всех баз из самого свежего снапшота (для ПКМ-хит-теста по врагам).
    pub fn latest_bases(&self) -> &[BaseSnap] {
        self.snapshots
            .back()
            .map_or(&[][..], |s| s.bases.as_slice())
    }

    /// Возвращает интерполированный срез всех баз на текущий момент кадра `now_ms`.
    ///
    /// Мы намеренно рисуем мир чуть в прошлом (`now_ms - interp_delay_ms`), чтобы
    /// почти всегда иметь пару соседних снапшотов `(prev, next)` по обе стороны
    /// от `render_time` и плавно скользить между ними без рывков и телепортаций.
    pub fn sample_bases(&self, now_ms: f64, tick_ms: f64, net: &NetConfig) -> Vec<BaseSnap> {
        let Some(newest) = self.snapshots.back() else {
            return Vec::new();
        };

        let interp_delay_ms = (tick_ms * net.interp_base_ticks
            + self.jitter_ms * net.interp_jitter_mult)
            .clamp(
                tick_ms * net.interp_min_ticks,
                tick_ms * net.interp_max_ticks,
            );
        let render_time = now_ms - interp_delay_ms;

        // Если в истории пока только 1 снапшот или сеть зависла и мы догнали последний —
        // просто отдаём самый свежий без экстраполяции (чтобы базы не улетали мимо).
        if self.snapshots.len() < 2 || render_time >= newest.recv_ms {
            return newest.bases.clone();
        }

        // Ищем пару соседних снапшотов `(a, b)`, между которыми лежит `render_time`.
        let mut pair: Option<(&TimedSnapshot, &TimedSnapshot)> = None;
        for i in 0..(self.snapshots.len() - 1) {
            if let (Some(a), Some(b)) = (self.snapshots.get(i), self.snapshots.get(i + 1))
                && a.recv_ms <= render_time
                && render_time <= b.recv_ms
            {
                pair = Some((a, b));
                break;
            }
        }

        // Если `render_time` оказался старее самого первого снапшота в окне — берём первый.
        let Some((prev, next)) = pair else {
            return self
                .snapshots
                .front()
                .map(|s| s.bases.clone())
                .unwrap_or_default();
        };

        let span = (next.recv_ms - prev.recv_ms).max(1.0);
        let t = ((render_time - prev.recv_ms) / span).clamp(0.0, 1.0) as f32;

        // Линейно интерполируем координаты и таймер щита для каждой базы.
        next.bases
            .iter()
            .map(|b_next| {
                if let Some(b_prev) = prev.bases.iter().find(|b| b.player_id == b_next.player_id) {
                    BaseSnap {
                        player_id: b_next.player_id,
                        x: b_prev.x + (b_next.x - b_prev.x) * t,
                        y: b_prev.y + (b_next.y - b_prev.y) * t,
                        shield_sec: b_prev.shield_sec + (b_next.shield_sec - b_prev.shield_sec) * t,
                        layout_version: b_next.layout_version,
                    }
                } else {
                    // Новая база, появившаяся только в `next`, сразу рисуется в своей позиции.
                    *b_next
                }
            })
            .collect()
    }
}
