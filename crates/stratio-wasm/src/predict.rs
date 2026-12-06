//! Клиентский предикт стройки и сверка с сервером (`stratio-wasm::predict`).
//!
//! Чтобы при высоком пинге (`?lag=200`) игра оставалась отзывчивой, клиент не ждёт
//! ответа сервера 200 мс после клика: он сразу кладёт команду в очередь `pending_cmds`,
//! списывает Энергию локально и рисует полупрозрачного «призрака» (`is_ghost = true`).
//! Когда сервер присылает `Snapshot` с `last_ack_seq >= seq`, команда удаляется из
//! очереди, и призрак бесшовно заменяется настоящим зданием из `BaseLayout`.

use std::collections::VecDeque;

use stratio_core::Building;
use stratio_protocol::{BuildingKind, SlotAddr};

/// Одна неподтверждённая сервером экономическая команда игрока.
pub enum PendingCmd {
    Build {
        seq: u32,
        kind: BuildingKind,
        addr: SlotAddr,
        cost: f32,
        hp: f32,
    },
    Upgrade {
        seq: u32,
        addr: SlotAddr,
        cost: f32,
        next_level: u8,
        next_max_hp: f32,
    },
    Sell {
        seq: u32,
        addr: SlotAddr,
        refund: f32,
    },
}

impl PendingCmd {
    fn seq(&self) -> u32 {
        match *self {
            Self::Build { seq, .. } | Self::Upgrade { seq, .. } | Self::Sell { seq, .. } => seq,
        }
    }
}

/// Очередь оптимистичных команд и расчёт предсказанного состояния своей базы.
pub struct Predictor {
    pending_cmds: VecDeque<PendingCmd>,
}

impl Predictor {
    pub fn new() -> Self {
        Self {
            pending_cmds: VecDeque::new(),
        }
    }

    /// Очищает все неподтверждённые команды (при переподключении WebSocket).
    pub fn clear(&mut self) {
        self.pending_cmds.clear();
    }

    /// Добавляет новую локально проверенную команду в хвост очереди.
    pub fn push(&mut self, cmd: PendingCmd) {
        self.pending_cmds.push_back(cmd);
    }

    /// Сверка по `last_ack_seq`: выкидывает из начала очереди все команды,
    /// которые сервер уже обработал (неважно, принял он их или отклонил).
    ///
    /// Поскольку номера `seq` выдаются строго по возрастанию (`1, 2, 3...`),
    /// достаточно проверять только голову `VecDeque`.
    pub fn ack(&mut self, last_ack_seq: u32) {
        while let Some(front) = self.pending_cmds.front() {
            if front.seq() <= last_ack_seq {
                self.pending_cmds.pop_front();
            } else {
                break;
            }
        }
    }

    /// Считает предсказанную Энергию игрока поверх авторитарной `server_energy`:
    /// вычитает цены всех ожидающих `Build`/`Upgrade` и прибавляет возвраты `Sell`.
    pub fn predicted_energy(&self, server_energy: f32) -> f32 {
        let mut energy = server_energy;
        for cmd in &self.pending_cmds {
            match *cmd {
                PendingCmd::Build { cost, .. } | PendingCmd::Upgrade { cost, .. } => {
                    energy = (energy - cost).max(0.0);
                }
                PendingCmd::Sell { refund, .. } => {
                    energy += refund;
                }
            }
        }
        energy
    }

    /// Строит предсказанный список зданий своей базы поверх серверного `server_buildings`.
    ///
    /// Возвращает пары `(Building, is_ghost)`:
    /// - `is_ghost == false` — здание уже подтверждено сервером;
    /// - `is_ghost == true` — локальный призрак постройки или апгрейда.
    ///
    /// Такой подход позволяет кликать 3 раза подряд на `?lag=200` и пристыковывать
    /// второй Генератор общим ребром к первому призраку ещё до ответа сервера.
    pub fn predicted_buildings(&self, server_buildings: &[Building]) -> Vec<(Building, bool)> {
        let mut result: Vec<(Building, bool)> =
            server_buildings.iter().copied().map(|b| (b, false)).collect();

        for cmd in &self.pending_cmds {
            match *cmd {
                PendingCmd::Build {
                    kind,
                    addr,
                    hp,
                    ..
                } => {
                    // Защита от задвоения на доли миллисекунды, когда `BaseLayout` уже пришёл
                    // с настоящим зданием, а `Snapshot` с новым `last_ack_seq` придёт на следующем фрейме.
                    if !result.iter().any(|(b, _)| b.addr == addr) {
                        result.push((
                            Building {
                                addr,
                                kind,
                                level: 1,
                                hp,
                                max_hp: hp,
                                repairing: false,
                                cooldown_left: 0.0,
                            },
                            true,
                        ));
                    }
                }
                PendingCmd::Upgrade {
                    addr,
                    next_level,
                    next_max_hp,
                    ..
                } => {
                    // Применяем апгрейд только если серверная раскладка ещё на старом уровне.
                    if let Some((b, is_ghost)) = result.iter_mut().find(|(b, _)| b.addr == addr)
                        && b.level < next_level
                    {
                        let bonus = (next_max_hp - b.max_hp).max(0.0);
                        b.level = next_level;
                        b.max_hp = next_max_hp;
                        b.hp = (b.hp + bonus).min(b.max_hp);
                        *is_ghost = true;
                    }
                }
                PendingCmd::Sell { addr, .. } => {
                    // При оптимистичной продаже сразу скрываем здание до ответа сервера.
                    result.retain(|(b, _)| b.addr != addr);
                }
            }
        }

        result
    }
}
