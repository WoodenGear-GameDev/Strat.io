use crate::types::{EntityId, PlayerId};

/// Finds the next live building of `victim_owner` along the line from `(from_rx, from_ry)`
/// toward the victim's HQ `(0, 0)`, falling back to the HQ itself.
pub(in super::super) fn find_next_focus_toward_hq(
    buildings: &[crate::types::Building],
    victim_owner: PlayerId,
    destroyed_id: EntityId,
    from_rx: f32,
    from_ry: f32,
) -> EntityId {
    let from_d = from_rx.hypot(from_ry);
    let mut hq_id: EntityId = 0;
    let mut best_id: EntityId = 0;
    let mut best_score = f32::INFINITY;

    let (dir_x, dir_y) = if from_d > 1.0 {
        (-from_rx / from_d, -from_ry / from_d)
    } else {
        (0.0, 0.0)
    };

    for b in buildings {
        if b.owner_id != victim_owner || b.hp == 0 || b.id == destroyed_id {
            continue;
        }
        if b.kind == 0 {
            hq_id = b.id;
            continue;
        }
        let bd = b.rel_x.hypot(b.rel_y);
        if bd >= from_d - 2.0 {
            continue;
        }
        // Prefer modules strictly closer to HQ and close to the line from destroyed_id -> HQ
        let vx = b.rel_x - from_rx;
        let vy = b.rel_y - from_ry;
        let proj = vx * dir_x + vy * dir_y;
        if proj <= 0.0 {
            continue;
        }
        let perp = (vx - dir_x * proj).hypot(vy - dir_y * proj);
        if perp <= 46.0 {
            let score = proj + perp * 0.5;
            if score < best_score {
                best_score = score;
                best_id = b.id;
            }
        }
    }

    if best_id != 0 {
        best_id
    } else {
        hq_id
    }
}
