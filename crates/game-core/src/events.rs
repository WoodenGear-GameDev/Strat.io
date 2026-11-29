use crate::types::PlayerId;

#[derive(Debug, Default)]
pub struct TickEvents {
    pub combat_heats: Vec<(f32, f32, f32)>,
    pub essence_drops: Vec<(f32, f32, f32, f32)>,
    pub energy_grants: Vec<(PlayerId, f32, f32)>,
    pub bot_escape_teleports: Vec<(PlayerId, bool)>,
}

impl TickEvents {
    pub fn clear(&mut self) {
        self.combat_heats.clear();
        self.essence_drops.clear();
        self.energy_grants.clear();
        self.bot_escape_teleports.clear();
    }
}
