//! Структуры состояния игрового мира (`stratio-core::state`).
//!
//! Всё хранится в плоских `Vec` без `HashMap` и без сетевых/системных зависимостей,
//! чтобы этот же код компилировался и на сервер, и в компактный WASM.

use stratio_protocol::{
    BalanceConfig, BuildingKind, BuildingLayoutItem, PlayerId, SlotAddr,
};

/// Одно здание, стоящее в конкретном слоте базы.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Building {
    /// Адрес на гекс-сетке базы (координаты гекса + `Full` или `Rhombus(0..=2)`).
    pub addr: SlotAddr,
    /// Тип здания (`Core` или `Generator`).
    pub kind: BuildingKind,
    /// Текущий 1-based уровень (`1` или `2`).
    pub level: u8,
    /// Текущее здоровье (`0.0..=max_hp`).
    pub hp: f32,
    /// Максимальное здоровье для текущего уровня.
    pub max_hp: f32,
    /// Включён ли сейчас постепенный ремонт этого здания.
    pub repairing: bool,
}

impl Building {
    /// Преобразует внутреннее здание ядра в сетевой элемент `BaseLayout`.
    pub fn to_layout_item(self) -> BuildingLayoutItem {
        BuildingLayoutItem {
            addr: self.addr,
            kind: self.kind,
            level: self.level,
            hp: self.hp,
            max_hp: self.max_hp,
            repairing: self.repairing,
        }
    }
}

/// Состояние базы одного игрока на арене.
#[derive(Debug, Clone)]
pub struct PlayerBase {
    pub player_id: PlayerId,
    /// Мировые координаты центра Ядра базы.
    pub x: f32,
    pub y: f32,
    /// Текущий запас Энергии игрока (может превышать `energy_cap` при оверкапе).
    pub energy: f32,
    /// Оставшееся время стартового щита неуязвимости Ядра (секунд).
    pub shield_sec: f32,
    /// Монотонная версия раскладки базы. Растёт на `+1` при постройке,
    /// апгрейде или продаже здания, чтобы сервер знал, кому переслать `BaseLayout`.
    pub layout_version: u32,
    /// Последний `seq` клиентской команды, уже обработанный сервером.
    pub last_ack_seq: u32,
    /// Все здания базы; первым элементом всегда стоит Ядро в `SlotAddr::CORE`.
    pub buildings: Vec<Building>,
}

impl PlayerBase {
    /// Создаёт новую базу игрока с Ядром Ур. 1, стартовой Энергией и стартовым щитом.
    pub fn new_at(player_id: PlayerId, x: f32, y: f32, cfg: &BalanceConfig) -> Self {
        let core = Building {
            addr: SlotAddr::CORE,
            kind: BuildingKind::Core,
            level: 1,
            hp: cfg.core.hp,
            max_hp: cfg.core.hp,
            repairing: false,
        };

        Self {
            player_id,
            x,
            y,
            energy: cfg.starting_energy,
            shield_sec: cfg.spawn_protection_sec,
            layout_version: 1,
            last_ack_seq: 0,
            buildings: vec![core],
        }
    }

    /// Ищет здание базы по точному адресу слота (только для чтения).
    pub fn find_building(&self, addr: SlotAddr) -> Option<&Building> {
        self.buildings.iter().find(|b| b.addr == addr)
    }

    /// Ищет здание базы по точному адресу слота (для изменения).
    pub fn find_building_mut(&mut self, addr: SlotAddr) -> Option<&mut Building> {
        self.buildings.iter_mut().find(|b| b.addr == addr)
    }

    /// Увеличивает `layout_version` на 1 (пропуская `0`, который означает «ещё не отправляли»).
    pub fn bump_layout_version(&mut self) {
        self.layout_version = self.layout_version.wrapping_add(1).max(1);
    }
}

/// Корневое состояние игровой комнаты (симулируется сервером на `20 Гц`).
pub struct World {
    pub(crate) tick: u32,
    pub(crate) next_player_id: PlayerId,
    pub(crate) bases: Vec<PlayerBase>,
}
