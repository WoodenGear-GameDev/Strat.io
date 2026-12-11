//! Централизованная конфигурация баланса (`docs/architecture.md` §3).
//! Поля добавляются по мере реализации механик на соответствующих шагах (YAGNI).

/// Единая структура параметров баланса, передаваемая в функции симуляции по ссылке `&BalanceConfig`.
#[derive(Debug, Default, Clone)]
pub struct BalanceConfig;

impl BalanceConfig {
    /// Возвращает встроенный конфиг баланса, доступный на сервере и в WASM без ФС.
    pub fn embedded() -> Self {
        Self
    }
}
