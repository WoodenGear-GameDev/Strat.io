// Клиентский конфиг камеры конкретного игрока (живёт только в `stratio-wasm`,
// серверу и `stratio-core` эти параметры не нужны).
#[derive(Debug, Clone, Copy)]
pub struct CameraConfig {
    pub default_zoom: f32,
    pub min_zoom: f32,
    pub max_zoom: f32,
    // Чувствительность зума колёсиком мыши (экспоненциальный шаг на пиксель прокрутки).
    pub wheel_zoom_sensitivity: f32,
}

impl CameraConfig {
    pub const fn default_config() -> Self {
        Self {
            default_zoom: 0.35,
            min_zoom: 0.08,
            max_zoom: 2.0,
            wheel_zoom_sensitivity: 0.0015,
        }
    }
}

impl Default for CameraConfig {
    fn default() -> Self {
        Self::default_config()
    }
}
