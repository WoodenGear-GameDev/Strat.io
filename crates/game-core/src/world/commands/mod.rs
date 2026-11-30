mod build;
mod tactical;

use crate::protocol::ClientMessage;
use crate::types::PlayerId;

use super::World;

impl World {
    pub fn apply_command(&mut self, player_id: PlayerId, cmd: ClientMessage) -> Option<u8> {
        let Some(player) = self.players.get_mut(&player_id) else {
            return Some(1);
        };
        let is_gameplay_cmd = matches!(
            cmd,
            ClientMessage::Build { .. }
                | ClientMessage::UpgradeBuilding { .. }
                | ClientMessage::SellBuilding { .. }
                | ClientMessage::ArmyCommand { .. }
                | ClientMessage::ConfigureBuilding { .. }
                | ClientMessage::TeleportZone { .. }
                | ClientMessage::RepairBuilding { .. }
                | ClientMessage::SetBaseMoveOrFocus { .. }
                | ClientMessage::SetSquadTarget { .. }
        );
        if is_gameplay_cmd {
            player.processed_cmd_seq = player.processed_cmd_seq.wrapping_add(1);
        }

        match cmd {
            ClientMessage::Build {
                building_kind,
                rel_x,
                rel_y,
            } => self.cmd_build(player_id, building_kind, rel_x, rel_y),
            ClientMessage::UpgradeBuilding { building_id } => {
                self.cmd_upgrade_building(player_id, building_id)
            }
            ClientMessage::SellBuilding { building_id } => {
                self.cmd_sell_building(player_id, building_id)
            }
            ClientMessage::ArmyCommand {
                squad,
                mode,
                target_x,
                target_y,
            } => self.cmd_army_command(player_id, squad, mode, target_x, target_y),
            ClientMessage::ConfigureBuilding { building_id, meta } => {
                self.cmd_configure_building(player_id, building_id, meta)
            }
            ClientMessage::TeleportZone { target_x, target_y } => {
                self.cmd_teleport_zone(player_id, target_x, target_y)
            }
            ClientMessage::RepairBuilding { building_id } => {
                self.cmd_repair_building(player_id, building_id)
            }
            ClientMessage::SetBaseMoveOrFocus {
                target_x,
                target_y,
                focus_building_id,
            } => self.cmd_set_base_move_or_focus(player_id, target_x, target_y, focus_building_id),
            ClientMessage::SetSquadTarget {
                squad,
                target_x,
                target_y,
                focus_building_id,
            } => self.cmd_set_squad_target(player_id, squad, target_x, target_y, focus_building_id),
            _ => None,
        }
    }
}
