#[derive(Debug, Clone, Copy)]
pub struct BalanceConfig {
    pub arena_radius: f32,
    pub ring1_radius: f32,
    pub ring2_radius: f32,
    pub spawn_max_radius: f32,
    pub tick_rate_hz: u16,
    pub dot_speed: f32,
    pub dot_radius: f32,
}

impl BalanceConfig {
    pub const fn default_config() -> Self {
        Self {
            arena_radius: 4500.0,
            ring1_radius: 2050.0,
            ring2_radius: 3300.0,
            spawn_max_radius: 1350.0,
            tick_rate_hz: 20,
            dot_speed: 320.0,
            dot_radius: 20.0,
        }
    }
}

impl Default for BalanceConfig {
    fn default() -> Self {
        Self::default_config()
    }
}
