use stratio_protocol::{BalanceConfig, DotSnap, PlayerId};

struct Dot {
    player_id: PlayerId,
    x: f32,
    y: f32,
    target_x: f32,
    target_y: f32,
    last_ack_seq: u32,
}

pub struct World {
    tick: u32,
    next_player_id: PlayerId,
    dots: Vec<Dot>,
}

impl World {
    pub fn new() -> Self {
        Self {
            tick: 0,
            next_player_id: 1,
            dots: Vec::new(),
        }
    }

    pub fn spawn_player(&mut self, cfg: &BalanceConfig) -> PlayerId {
        let player_id = self.next_player_id;
        self.next_player_id = self.next_player_id.wrapping_add(1).max(1);

        // Детерминированный разброс по золотому углу внутри Кольца 1 (без RNG).
        let idx = player_id as f32;
        let angle = idx * 2.399_963_1;
        let radius = cfg.spawn_max_radius * (0.35 + 0.55 * ((idx * 0.618_034) % 1.0));
        let (x, y) = clamp_to_circle(
            angle.cos() * radius,
            angle.sin() * radius,
            (cfg.arena_radius - cfg.dot_radius).max(0.0),
        );

        debug_assert!(x.is_finite() && y.is_finite());

        self.dots.push(Dot {
            player_id,
            x,
            y,
            target_x: x,
            target_y: y,
            last_ack_seq: 0,
        });

        player_id
    }

    pub fn remove_player(&mut self, player_id: PlayerId) {
        self.dots.retain(|dot| dot.player_id != player_id);
    }

    pub fn set_move_target(
        &mut self,
        player_id: PlayerId,
        seq: u32,
        target_x: f32,
        target_y: f32,
        cfg: &BalanceConfig,
    ) {
        if !target_x.is_finite() || !target_y.is_finite() {
            return;
        }

        let max_r = (cfg.arena_radius - cfg.dot_radius).max(0.0);
        let (tx, ty) = clamp_to_circle(target_x, target_y, max_r);

        if let Some(dot) = self.dots.iter_mut().find(|d| d.player_id == player_id) {
            dot.target_x = tx;
            dot.target_y = ty;
            dot.last_ack_seq = seq;
        }
    }

    pub fn step(&mut self, dt: f32, cfg: &BalanceConfig) {
        debug_assert!(dt.is_finite() && dt >= 0.0);
        self.tick = self.tick.wrapping_add(1);

        let max_step = cfg.dot_speed * dt;
        let max_r = (cfg.arena_radius - cfg.dot_radius).max(0.0);

        for dot in &mut self.dots {
            let dx = dot.target_x - dot.x;
            let dy = dot.target_y - dot.y;
            let dist_sq = dx * dx + dy * dy;

            if dist_sq <= max_step * max_step {
                dot.x = dot.target_x;
                dot.y = dot.target_y;
            } else {
                let dist = dist_sq.sqrt();
                dot.x += (dx / dist) * max_step;
                dot.y += (dy / dist) * max_step;
            }

            let (cx, cy) = clamp_to_circle(dot.x, dot.y, max_r);
            dot.x = cx;
            dot.y = cy;

            debug_assert!(dot.x.is_finite() && dot.y.is_finite());
            debug_assert!(dot.x * dot.x + dot.y * dot.y <= cfg.arena_radius * cfg.arena_radius + 1.0);
        }
    }

    pub fn snapshot_dots(&self) -> Vec<DotSnap> {
        self.dots
            .iter()
            .map(|d| DotSnap {
                player_id: d.player_id,
                x: d.x,
                y: d.y,
            })
            .collect()
    }

    pub fn last_ack_seq(&self, player_id: PlayerId) -> u32 {
        self.dots
            .iter()
            .find(|d| d.player_id == player_id)
            .map_or(0, |d| d.last_ack_seq)
    }

    pub fn tick(&self) -> u32 {
        self.tick
    }
}

impl Default for World {
    fn default() -> Self {
        Self::new()
    }
}

fn clamp_to_circle(x: f32, y: f32, max_radius: f32) -> (f32, f32) {
    let dist_sq = x * x + y * y;
    let max_sq = max_radius * max_radius;
    if dist_sq > max_sq && dist_sq > 0.0 {
        let scale = max_radius / dist_sq.sqrt();
        (x * scale, y * scale)
    } else {
        (x, y)
    }
}
