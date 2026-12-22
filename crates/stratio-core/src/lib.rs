//! Общее игровое ядро правил Stratio (`stratio-core`).
//! Опирается на docs/architecture.md §2–§3 и AGENTS.md §5:
//! единая правда правил для сервера (`stratio-game`), симулятора (`stratio-sim`) и клиента (`stratio-wasm`),
//! без сети, асинхронности, системного времени ОС и доступа к ФС в рантайме.

pub mod ai;
pub mod arena;
pub mod building;
pub mod collisions;
pub mod combat;
pub mod command;
pub mod config;
pub mod drone;
pub mod economy;
pub mod grid;
pub mod movement;
pub(crate) mod orders;
pub mod pve;
pub mod spatial;
pub mod targeting;
pub mod tick;
pub mod types;
pub mod vision;
pub mod world;

// Реэкспорт, чтобы внешние крейты писали `stratio_core::BalanceConfig`
// вместо более длинного `stratio_core::config::BalanceConfig`.
pub use config::BalanceConfig;
