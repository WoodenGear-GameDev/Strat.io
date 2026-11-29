/// Flat 2D spatial hash grid with zero-allocation per-tick clearing.
pub struct SpatialGrid {
    origin: f32,
    inv_cell_size: f32,
    cols: usize,
    cells: Vec<Vec<(usize, f32, f32)>>,
    touched: Vec<usize>,
}

impl SpatialGrid {
    pub fn new(cell_size: f32) -> Self {
        Self::new_for_world(3400.0, cell_size)
    }

    pub fn new_for_world(map_radius: f32, cell_size: f32) -> Self {
        let cs = cell_size.max(1.0);
        let extent = map_radius.max(512.0) + cs * 2.0;
        let cols = ((extent * 2.0) / cs).ceil() as usize + 1;
        let total = cols * cols;
        Self {
            origin: -extent,
            inv_cell_size: 1.0 / cs,
            cols,
            cells: vec![Vec::new(); total],
            touched: Vec::with_capacity(256),
        }
    }

    #[inline]
    pub fn clear(&mut self) {
        for &ci in &self.touched {
            self.cells[ci].clear();
        }
        self.touched.clear();
    }

    #[inline]
    fn cell_coord(&self, v: f32) -> usize {
        let max_idx = (self.cols - 1) as isize;
        (((v - self.origin) * self.inv_cell_size).floor() as isize).clamp(0, max_idx) as usize
    }

    #[inline]
    pub fn insert(&mut self, idx: usize, x: f32, y: f32) {
        let cx = self.cell_coord(x);
        let cy = self.cell_coord(y);
        let ci = cy * self.cols + cx;
        let bucket = &mut self.cells[ci];
        if bucket.is_empty() {
            self.touched.push(ci);
        }
        bucket.push((idx, x, y));
    }

    #[inline]
    pub fn for_each_in_radius(
        &self,
        x: f32,
        y: f32,
        radius: f32,
        mut f: impl FnMut(usize, f32, f32, f32),
    ) {
        let min_cx = self.cell_coord(x - radius);
        let max_cx = self.cell_coord(x + radius);
        let min_cy = self.cell_coord(y - radius);
        let max_cy = self.cell_coord(y + radius);
        let r2 = radius * radius;
        let cols = self.cols;

        for cy in min_cy..=max_cy {
            let row = cy * cols;
            for cx in min_cx..=max_cx {
                let bucket = &self.cells[row + cx];
                for &(idx, bx, by) in bucket {
                    let dx = bx - x;
                    let dy = by - y;
                    let d2 = dx * dx + dy * dy;
                    if d2 <= r2 {
                        f(idx, bx, by, d2);
                    }
                }
            }
        }
    }

    /// Like `for_each_in_radius`, but stops early as soon as `f` returns `false`.
    #[inline]
    pub fn for_each_in_radius_until(
        &self,
        x: f32,
        y: f32,
        radius: f32,
        mut f: impl FnMut(usize, f32, f32, f32) -> bool,
    ) {
        let min_cx = self.cell_coord(x - radius);
        let max_cx = self.cell_coord(x + radius);
        let min_cy = self.cell_coord(y - radius);
        let max_cy = self.cell_coord(y + radius);
        let r2 = radius * radius;
        let cols = self.cols;

        for cy in min_cy..=max_cy {
            let row = cy * cols;
            for cx in min_cx..=max_cx {
                let bucket = &self.cells[row + cx];
                for &(idx, bx, by) in bucket {
                    let dx = bx - x;
                    let dy = by - y;
                    let d2 = dx * dx + dy * dy;
                    if d2 <= r2 && !f(idx, bx, by, d2) {
                        return;
                    }
                }
            }
        }
    }

    pub fn query_radius(&self, x: f32, y: f32, radius: f32, out: &mut Vec<(usize, f32, f32)>) {
        out.clear();
        let min_cx = self.cell_coord(x - radius);
        let max_cx = self.cell_coord(x + radius);
        let min_cy = self.cell_coord(y - radius);
        let max_cy = self.cell_coord(y + radius);
        let r2 = radius * radius;
        let cols = self.cols;

        for cy in min_cy..=max_cy {
            let row = cy * cols;
            for cx in min_cx..=max_cx {
                let bucket = &self.cells[row + cx];
                for &(idx, bx, by) in bucket {
                    let dx = bx - x;
                    let dy = by - y;
                    if dx * dx + dy * dy <= r2 {
                        out.push((idx, bx, by));
                    }
                }
            }
        }
    }
}

/// Physical line-of-sight raycast along segment `(x0, y0) -> (x1, y1)` against live enemy buildings.
/// Friendly buildings (`b_owner == shooter_owner`) NEVER block fire.
/// Returns the FIRST enemy building hit along the ray: `(bid, bi, bx, by, br, bkind)`.
#[allow(clippy::too_many_arguments)]
pub fn raycast_first_enemy_building(
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    shooter_owner: u32,
    extra_pad: f32,
    b_grid: &SpatialGrid,
    building_snap: &[Option<(u32, u32, f32, f32, f32, u32, u8)>],
    mut can_hit_owner: impl FnMut(u32) -> bool,
) -> Option<(u32, usize, f32, f32, f32, u8)> {
    let dx = x1 - x0;
    let dy = y1 - y0;
    let len2 = dx * dx + dy * dy;
    if len2 <= 1e-6 {
        return None;
    }
    let len = len2.sqrt();
    let dir_x = dx / len;
    let dir_y = dy / len;
    let mid_x = (x0 + x1) * 0.5;
    let mid_y = (y0 + y1) * 0.5;
    let query_r = len * 0.5 + 42.0 + extra_pad;

    let mut best_t = f32::INFINITY;
    let mut best: Option<(u32, usize, f32, f32, f32, u8)> = None;

    b_grid.for_each_in_radius(mid_x, mid_y, query_r, |bi, bx, by, _d2| {
        let Some((bid, b_owner, _, _, br, bhp, bkind)) = building_snap[bi] else {
            return;
        };
        if b_owner == shooter_owner || bhp == 0 || !can_hit_owner(b_owner) {
            return;
        }

        let r = br + extra_pad;
        let rx = bx - x0;
        let ry = by - y0;
        let proj = rx * dir_x + ry * dir_y;
        // Quick reject behind start or past segment end
        if proj < -r || proj > len + r {
            return;
        }
        let clamped_proj = proj.clamp(0.0, len);
        let px = x0 + dir_x * clamped_proj;
        let py = y0 + dir_y * clamped_proj;
        let perp2 = (bx - px) * (bx - px) + (by - py) * (by - py);
        if perp2 > r * r {
            return;
        }
        let half_chord = (r * r - perp2).max(0.0).sqrt();
        let t_enter = (proj - half_chord).max(0.0);
        if t_enter <= len && t_enter < best_t {
            best_t = t_enter;
            best = Some((bid, bi, bx, by, br, bkind));
        }
    });

    best
}
