use std::collections::VecDeque;

use crate::grid::{Cell, GeoGrid, Probe};

/// GENERIC: cell sizes and grid size chosen so the finest level covers ARC 20 / ROSE 40 and the
/// coarsest the 640 nm ring.
pub const LEVEL_CELL_NM: [f64; 4] = [0.25, 1.0, 4.0, 8.0];
pub const GRID_N: usize = 176;
pub const MAX_MISS_TRIES: u8 = 3;
pub const MISS_RETRY_FRAMES: u32 = 120;
/// X-Plane has scenery only within a degree or two of the aircraft, so cells further ahead miss and are
/// given up long before the aircraft gets there. This often, one level (in turn) tries a single given-up
/// cell of every one-degree scenery tile again; a hit means the tile has loaded since, and all its misses
/// are probed anew.
pub const TILE_CHECK_FRAMES: u32 = 150;
/// At most this share of a frame's budget goes to those checks.
const TILE_CHECK_BUDGET_DIVISOR: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProbeRequest {
    pub level: usize,
    pub i: usize,
    pub j: usize,
    pub lat: f64,
    pub lon: f64,
    pub generation: u64,
}

#[derive(Clone, Debug)]
pub struct Scheduler {
    order: Vec<(i32, i32)>,
    n: usize,
}

impl Scheduler {
    pub fn new(n: usize) -> Self {
        let h = (n / 2) as i32;
        let mut order: Vec<(i32, i32)> = (0..n as i32).flat_map(|j| (0..n as i32).map(move |i| (i - h, j - h))).collect();
        order.sort_by_key(|&(x, y)| (x * x + y * y, y, x));
        Scheduler { order, n }
    }

    /// Up to `budget` cells of `grid` to probe: unknown cells (and misses due a retry) nearest first,
    /// those ahead of the track (or inside a quarter of the grid) before those behind.
    pub fn pick(&self, grid: &GeoGrid, level: usize, track_deg: f64, retry_misses: bool, budget: usize, out: &mut Vec<ProbeRequest>) {
        if budget == 0 || grid.n != self.n {
            return;
        }
        let (s, c) = track_deg.to_radians().sin_cos();
        let near = (self.n as i32 / 4).pow(2);
        let tries = if retry_misses { MAX_MISS_TRIES } else { 1 };
        let h = (self.n / 2) as i32;
        let start = out.len();
        for pass in 0..2 {
            for &(x, y) in &self.order {
                if out.len() - start >= budget {
                    return;
                }
                let ahead = x as f64 * s + y as f64 * c >= 0. || x * x + y * y <= near;
                if ahead != (pass == 0) {
                    continue;
                }
                let (i, j) = ((x + h) as usize, (y + h) as usize);
                if grid.cell(i, j).needs_probe(tries) {
                    let (lat, lon) = grid.cell_centre(i, j);
                    out.push(ProbeRequest { level, i, j, lat, lon, generation: grid.generation });
                }
            }
        }
    }
}

/// Every level of the probe grid around the aircraft and the scheduler that fills them.
#[derive(Clone, Debug)]
pub struct TerrainMap {
    pub levels: Vec<GeoGrid>,
    scheduler: Scheduler,
    frame: u32,
    tile_checks: VecDeque<ProbeRequest>,
    /// Each level's generation when a plan last found nothing to probe: until one changes, the next
    /// plan (other than a miss retry) would find nothing again, so it skips the full scan of every grid.
    idle: Option<Vec<u64>>,
}

impl Default for TerrainMap {
    fn default() -> Self {
        Self::new(GRID_N, &LEVEL_CELL_NM)
    }
}

impl TerrainMap {
    pub fn new(n: usize, cells_nm: &[f64]) -> Self {
        let levels: Vec<GeoGrid> = cells_nm.iter().map(|&c| GeoGrid::new(n, c)).collect();
        let n = levels.first().map_or(n, |g| g.n);
        TerrainMap { levels, scheduler: Scheduler::new(n), frame: 0, tile_checks: VecDeque::new(), idle: None }
    }

    /// The finest level whose grid still covers `radius_nm` around the aircraft.
    pub fn level_for(&self, radius_nm: f64) -> usize {
        self.levels.iter().position(|g| g.half_width_nm() * 0.95 >= radius_nm).unwrap_or(self.levels.len().saturating_sub(1))
    }

    /// Recentres every level and returns this frame's probes: most of the budget on the level the
    /// displays need, the rest on the others, finest first.
    pub fn plan(&mut self, lat: f64, lon: f64, track_deg: f64, needed_radius_nm: f64, budget: usize) -> Vec<ProbeRequest> {
        self.frame = self.frame.wrapping_add(1);
        for g in self.levels.iter_mut() {
            g.recentre(lat, lon);
        }
        self.queue_tile_checks();
        let checks = self.tile_checks.len().min(budget / TILE_CHECK_BUDGET_DIVISOR);
        let mut out: Vec<ProbeRequest> = self.tile_checks.drain(..checks).collect();
        out.extend(self.plan_cells(track_deg, needed_radius_nm, budget - checks));
        out
    }

    fn queue_tile_checks(&mut self) {
        if self.levels.is_empty() || !self.tile_checks.is_empty() || self.frame % TILE_CHECK_FRAMES != 0 {
            return;
        }
        let check = (self.frame / TILE_CHECK_FRAMES) as usize;
        let level = check % self.levels.len();
        let g = &self.levels[level];
        for (i, j) in g.given_up_by_tile(MAX_MISS_TRIES, check / self.levels.len()) {
            let (lat, lon) = g.cell_centre(i, j);
            self.tile_checks.push_back(ProbeRequest { level, i, j, lat, lon, generation: g.generation });
        }
    }

    /// This frame's unknown cells and due miss retries.
    fn plan_cells(&mut self, track_deg: f64, needed_radius_nm: f64, budget: usize) -> Vec<ProbeRequest> {
        let retry = self.frame % MISS_RETRY_FRAMES == 0;
        let generations: Vec<u64> = self.levels.iter().map(|g| g.generation).collect();
        if !retry && self.idle.as_ref() == Some(&generations) {
            return Vec::new();
        }
        let main = self.level_for(needed_radius_nm);
        let mut out = Vec::with_capacity(budget);
        self.scheduler.pick(&self.levels[main], main, track_deg, retry, budget * 3 / 4, &mut out);
        for (k, g) in self.levels.iter().enumerate() {
            if k != main {
                let left = budget.saturating_sub(out.len());
                self.scheduler.pick(g, k, track_deg, retry, left, &mut out);
            }
        }
        let left = budget.saturating_sub(out.len());
        if left > 0 {
            let taken = out.iter().filter(|r| r.level == main).count();
            let mut more = Vec::new();
            self.scheduler.pick(&self.levels[main], main, track_deg, retry, taken + left, &mut more);
            out.extend(more.into_iter().skip(taken));
        }
        self.idle = out.is_empty().then_some(generations);
        out
    }

    /// Stores a probe made for `req`; dropped when its grid moved since it was planned.
    pub fn store(&mut self, req: &ProbeRequest, probe: Probe) -> bool {
        let Some(g) = self.levels.get_mut(req.level) else { return false };
        if g.generation != req.generation && g.index_of(req.lat, req.lon) != Some((req.i, req.j)) {
            return false;
        }
        let missed = matches!(g.cell(req.i, req.j), Cell::Miss { .. });
        g.store(req.i, req.j, probe);
        if missed && matches!(probe, Probe::Hit { .. }) {
            g.forget_misses_in_tile(req.i, req.j);
        }
        true
    }

    /// Elevation in feet from the finest level that has the point.
    pub fn elevation_ft(&self, lat: f64, lon: f64) -> Option<f64> {
        self.levels.iter().find_map(|g| g.elevation_at(lat, lon).and_then(|c| c.elevation_ft()))
    }

    pub fn filled(&self, level: usize) -> f64 {
        let g = &self.levels[level];
        g.cells().iter().filter(|c| c.elevation_ft().is_some()).count() as f64 / g.cells().len() as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn world(lat: f64, lon: f64) -> Probe {
        Probe::Hit { elevation_ft: 1000. + 100. * lat + 10. * lon, water: false }
    }

    #[test]
    fn the_budget_is_respected_and_nearest_cells_come_first() {
        let mut m = TerrainMap::new(32, &[1.0, 4.0]);
        let reqs = m.plan(45., 7., 0., 10., 50);
        assert!(reqs.len() <= 50 && !reqs.is_empty());
        let first = reqs[0];
        assert_eq!(first.level, 0);
        let (n, e) = GeoGrid::ne_nm(45., 7., first.lat, first.lon);
        assert!(n.hypot(e) <= 1.5);
    }

    #[test]
    fn cells_ahead_of_the_track_are_probed_before_those_behind() {
        let mut m = TerrainMap::new(64, &[1.0]);
        let reqs = m.plan(0., 0., 90., 10., 4096);
        let far: Vec<_> = reqs.iter().map(|r| GeoGrid::ne_nm(0., 0., r.lat, r.lon)).filter(|(n, e)| n.hypot(*e) > 20.).collect();
        let first_behind = far.iter().position(|(_, e)| *e < -1.).unwrap();
        assert!(far[..first_behind].iter().all(|(_, e)| *e >= -1.));
    }

    #[test]
    fn the_grid_fills_up_and_then_asks_for_nothing() {
        let mut m = TerrainMap::new(16, &[1.0]);
        for _ in 0..10 {
            for r in m.plan(30., 30., 0., 5., 64) {
                assert!(m.store(&r, world(r.lat, r.lon)));
            }
        }
        assert_eq!(m.filled(0), 1.0);
        assert!(m.plan(30., 30., 0., 5., 64).is_empty());
        let e = m.elevation_ft(30., 30.).unwrap();
        assert!((e - (1000. + 3000. + 300.)).abs() < 20.);
    }

    #[test]
    fn an_idle_map_skips_the_scan_until_its_grid_moves() {
        let mut m = TerrainMap::new(16, &[1.0]);
        for _ in 0..10 {
            for r in m.plan(30., 30., 0., 5., 64) {
                m.store(&r, world(r.lat, r.lon));
            }
        }
        assert!(m.plan(30., 30., 0., 5., 64).is_empty());
        assert!(m.idle.is_some());
        // Far enough to move the grid: new cells to probe straight away.
        assert!(!m.plan(30.2, 30., 0., 5., 64).is_empty());
        assert!(m.idle.is_none());
    }

    #[test]
    fn misses_are_retried_later_but_not_every_frame() {
        let mut m = TerrainMap::new(8, &[1.0]);
        for r in m.plan(0., 0., 0., 2., 64) {
            m.store(&r, Probe::Miss);
        }
        assert!(m.plan(0., 0., 0., 2., 64).is_empty());
        let mut retried = false;
        for _ in 0..MISS_RETRY_FRAMES {
            if !m.plan(0., 0., 0., 2., 64).is_empty() {
                retried = true;
            }
        }
        assert!(retried);
    }

    #[test]
    fn the_level_follows_the_range() {
        let m = TerrainMap::default();
        assert_eq!(m.level_for(10.), 0);
        assert_eq!(m.level_for(40.), 1);
        assert_eq!(m.level_for(160.), 2);
        assert_eq!(m.level_for(640.), 3);
    }

    /// X-Plane's scenery as the plugin sees it: whole one-degree tiles, the aircraft's own and
    /// those around it; a probe elsewhere misses.
    fn loaded(aircraft: (f64, f64), lat: f64, lon: f64) -> Probe {
        let near = |a: f64, b: f64| (a.floor() - b.floor()).abs() <= 1.;
        if near(aircraft.0, lat) && near(aircraft.1, lon) {
            world(lat, lon)
        } else {
            Probe::Miss
        }
    }

    #[test]
    fn scenery_that_loads_later_is_picked_up_along_the_flight() {
        use crate::profile::{profile_along, ProfilePoint};
        let mut m = TerrainMap::default();
        // 460 kt north along 152.9E from 33.9S, 60 frames a second, 40 nm range as in flight YSNF-YBCG.
        let (mut lat, lon) = (-33.9, 152.9);
        let step = 460. / 3600. / 60. / 60.;
        let (mut unknown, mut total) = (0, 0);
        for frame in 0..40 * 60 * 60 {
            for r in m.plan(lat, lon, 0., 40., 256) {
                let p = loaded((lat, lon), r.lat, r.lon);
                m.store(&r, p);
            }
            if frame > 3600 && frame % 600 == 0 {
                let p = profile_along(&m, &[(lat, lon), (lat + 2., lon)], 40., 1., 1.);
                unknown += p.iter().filter(|p| **p == ProfilePoint::Unknown).count();
                total += p.len();
            }
            lat += step;
        }
        assert!(unknown * 100 < total, "{unknown} of {total} points unknown");
    }
}
