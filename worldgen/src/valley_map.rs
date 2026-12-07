use std::time::Instant;

use glam::DVec2;
use noise::SuperSimplex;

use crate::{
    grid::Grid,
    noise_fns::{catmull_rom, fbm, hash_u64, lerp, ridged_fbm, sample, smoothstep},
    params::ValleyParams,
};

/// Slopes below this (1:20) count as buildable for railways, canals and factories.
pub const BUILDABLE_SLOPE: f64 = 0.05;
/// Cells with a mountain mask below this count as valley floor.
const FLOOR_MASK_THRESHOLD: f64 = 0.02;

/// Width of the band inside the map edge where sampling blends from the grid to the analytic shape.
const EDGE_BLEND_M: f64 = 64.0;

/// The coarse, whole-world map stage: generated once per world, sampled by chunks.
/// Outside the map, the analytic shape continues as endless mountains and open sea.
pub struct ValleyMap {
    pub params: ValleyParams,
    shape: ValleyShape,
    /// World xz of the centre of cell (0, 0).
    origin: DVec2,
    pub height: Grid<f32>,
    /// 0 on the valley floor, rising to 1 in the mountains.
    pub mountain_mask: Grid<f32>,
}

pub struct FloorStats {
    pub floor_area_km2: f64,
    pub buildable_share: f64,
}

struct ValleyShape {
    params: ValleyParams,
    /// Points from the valley through the outlet towards the sea.
    outlet_direction: DVec2,
    cos_outlet_outer: f64,
    cos_outlet_inner: f64,
    warp_x: SuperSimplex,
    warp_z: SuperSimplex,
    massif: SuperSimplex,
    ridges: SuperSimplex,
    hills: SuperSimplex,
    plains: SuperSimplex,
}

struct ShapeSample {
    height: f64,
    mountain_mask: f64,
}

impl ValleyShape {
    fn new(seed: u32, params: ValleyParams) -> Self {
        let angle =
            (hash_u64(seed as u64) >> 11) as f64 / (1u64 << 53) as f64 * std::f64::consts::TAU;
        Self {
            outlet_direction: DVec2::new(libm::cos(angle), libm::sin(angle)),
            cos_outlet_outer: libm::cos(params.outlet_half_angle),
            cos_outlet_inner: libm::cos(params.outlet_half_angle * 0.4),
            params,
            warp_x: SuperSimplex::new(seed.wrapping_add(1)),
            warp_z: SuperSimplex::new(seed.wrapping_add(2)),
            massif: SuperSimplex::new(seed.wrapping_add(9)),
            ridges: SuperSimplex::new(seed.wrapping_add(3)),
            hills: SuperSimplex::new(seed.wrapping_add(4)),
            plains: SuperSimplex::new(seed.wrapping_add(5)),
        }
    }

    fn sample(&self, p: DVec2) -> ShapeSample {
        let params = &self.params;

        let warp_p = p / params.basin_warp_wavelength_m;
        let warp = DVec2::new(fbm(&self.warp_x, warp_p, 3), fbm(&self.warp_z, warp_p, 3));
        let warped = p + warp * params.basin_warp_m;
        let radial = warped.length();

        let ring = smoothstep(
            params.valley_radius_m,
            params.valley_radius_m + params.ring_width_m,
            radial,
        );
        let cos_to_outlet = warped.dot(self.outlet_direction) / radial.max(1.0);
        let outlet_gap = smoothstep(self.cos_outlet_outer, self.cos_outlet_inner, cos_to_outlet);
        let toward_sea = warped.dot(self.outlet_direction);
        let sea = smoothstep(
            params.coast_distance_m - params.coast_slope_width_m,
            params.coast_distance_m + params.coast_slope_width_m,
            toward_sea,
        );
        let land_mountain_mask = ring * (1.0 - outlet_gap);

        let massif = smoothstep(
            0.25,
            0.75,
            fbm(&self.massif, p / params.massif_wavelength_m, 3) * 0.5 + 0.5,
        );
        let ridges = ridged_fbm(&self.ridges, p / params.ridge_wavelength_m, 5);
        let relief = params.mountain_relief_m * massif * lerp(0.5, 1.0, ridges);
        let mountains = land_mountain_mask * (params.mountain_base_m + relief);

        let plains_noise = sample(&self.plains, p / params.plains_wavelength_m) * 0.5 + 0.5;
        let plains = smoothstep(0.42, 0.58, plains_noise + params.plains_coverage - 0.5);
        let foothills = smoothstep(0.0, 0.35, ring);
        let hilliness = (1.0 - plains).max(foothills) * lerp(1.0, 0.3, outlet_gap);
        let hills_noise = fbm(&self.hills, p / params.hills_wavelength_m, 4) * 0.5 + 0.5;
        let hills = hills_noise * hills_noise * params.hills_height_m * hilliness;

        let tilt_distance =
            (p.dot(self.outlet_direction) / params.valley_radius_m).clamp(-2.0, 2.0);
        let tilt = -params.floor_tilt_m * tilt_distance;
        let land = params.floor_y + tilt + hills + mountains;

        let open_sea = smoothstep(
            params.coast_distance_m,
            params.coast_distance_m + params.shelf_width_m,
            toward_sea,
        );
        let seabed =
            params.sea_level_y - lerp(params.shore_depth_m, params.open_sea_depth_m, open_sea);

        ShapeSample {
            height: lerp(land, seabed, sea),
            mountain_mask: land_mountain_mask * (1.0 - sea),
        }
    }
}

impl ValleyMap {
    pub fn generate(seed: u32, params: ValleyParams) -> Self {
        let start = Instant::now();
        let side = (params.map_size_m / params.cell_size_m).round() as usize;
        let origin = DVec2::splat(-params.map_size_m / 2.0 + params.cell_size_m / 2.0);

        let shape = ValleyShape::new(seed, params.clone());
        let samples = Grid::from_fn(side, |x, z| {
            let sample = shape.sample(origin + DVec2::new(x as f64, z as f64) * params.cell_size_m);
            (sample.height as f32, sample.mountain_mask as f32)
        });
        let height = Grid::from_fn(side, |x, z| samples.get(x, z).0);
        let mountain_mask = Grid::from_fn(side, |x, z| samples.get(x, z).1);

        log::info!(
            "Generated {side}x{side} valley map in {:.0} ms",
            start.elapsed().as_secs_f64() * 1000.0
        );

        Self {
            params,
            shape,
            origin,
            height,
            mountain_mask,
        }
    }

    pub fn side(&self) -> usize {
        self.height.side()
    }

    pub fn cell_center(&self, x: usize, z: usize) -> DVec2 {
        self.origin + DVec2::new(x as f64, z as f64) * self.params.cell_size_m
    }

    fn grid_coords(&self, world: DVec2) -> DVec2 {
        (world - self.origin) / self.params.cell_size_m
    }

    /// 1 inside the map, falling to 0 at its edge, where the analytic shape takes over.
    fn grid_weight(&self, world: DVec2) -> f64 {
        let half = self.params.map_size_m / 2.0;
        let edge_distance = world.x.abs().max(world.y.abs());
        1.0 - smoothstep(
            half - EDGE_BLEND_M,
            half - 2.0 * self.params.cell_size_m,
            edge_distance,
        )
    }

    fn blend_with_shape(
        &self,
        world: DVec2,
        from_grid: impl FnOnce() -> f64,
        from_shape: impl FnOnce(ShapeSample) -> f64,
    ) -> f64 {
        let weight = self.grid_weight(world);
        if weight >= 1.0 {
            return from_grid();
        }
        let analytic = from_shape(self.shape.sample(world));
        if weight <= 0.0 {
            analytic
        } else {
            lerp(analytic, from_grid(), weight)
        }
    }

    pub fn height_at(&self, world: DVec2) -> f64 {
        self.blend_with_shape(world, || self.grid_height_at(world), |s| s.height)
    }

    pub fn mountain_mask_at(&self, world: DVec2) -> f64 {
        self.blend_with_shape(
            world,
            || self.grid_mountain_mask_at(world),
            |s| s.mountain_mask,
        )
    }

    /// Bicubic (Catmull-Rom) height from the grid.
    fn grid_height_at(&self, world: DVec2) -> f64 {
        let grid = self.grid_coords(world);
        let base = grid.floor();
        let t = grid - base;
        let (base_x, base_z) = (base.x as i64, base.y as i64);

        let mut rows = [0.0; 4];
        for (j, row) in rows.iter_mut().enumerate() {
            let z = base_z - 1 + j as i64;
            let h = |i: i64| self.height.get_clamped(base_x - 1 + i, z) as f64;
            *row = catmull_rom(h(0), h(1), h(2), h(3), t.x);
        }
        catmull_rom(rows[0], rows[1], rows[2], rows[3], t.y)
    }

    fn grid_mountain_mask_at(&self, world: DVec2) -> f64 {
        let grid = self.grid_coords(world);
        let base = grid.floor();
        let t = grid - base;
        let (x, z) = (base.x as i64, base.y as i64);
        let m = |dx: i64, dz: i64| self.mountain_mask.get_clamped(x + dx, z + dz) as f64;
        lerp(
            lerp(m(0, 0), m(1, 0), t.x),
            lerp(m(0, 1), m(1, 1), t.x),
            t.y,
        )
    }

    /// Rise over run from central differences between neighbouring cells.
    pub fn slope_at_cell(&self, x: usize, z: usize) -> f64 {
        let (x, z) = (x as i64, z as i64);
        let h = |x: i64, z: i64| self.height.get_clamped(x, z) as f64;
        let dx = (h(x + 1, z) - h(x - 1, z)) / (2.0 * self.params.cell_size_m);
        let dz = (h(x, z + 1) - h(x, z - 1)) / (2.0 * self.params.cell_size_m);
        (dx * dx + dz * dz).sqrt()
    }

    pub fn floor_stats(&self) -> FloorStats {
        let side = self.side();
        let mut floor_cells = 0usize;
        let mut buildable_cells = 0usize;
        for z in 0..side {
            for x in 0..side {
                let is_floor = (self.mountain_mask.get(x, z) as f64) < FLOOR_MASK_THRESHOLD
                    && self.height.get(x, z) as f64 > self.params.sea_level_y;
                if is_floor {
                    floor_cells += 1;
                    if self.slope_at_cell(x, z) < BUILDABLE_SLOPE {
                        buildable_cells += 1;
                    }
                }
            }
        }
        let cell_area_km2 = (self.params.cell_size_m / 1000.0).powi(2);
        FloorStats {
            floor_area_km2: floor_cells as f64 * cell_area_km2,
            buildable_share: buildable_cells as f64 / floor_cells.max(1) as f64,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_seed_gives_identical_map() {
        let a = ValleyMap::generate(7, ValleyParams::default());
        let b = ValleyMap::generate(7, ValleyParams::default());
        let bits = |grid: &Grid<f32>| grid.cells().iter().map(|v| v.to_bits()).collect::<Vec<_>>();
        assert_eq!(bits(&a.height), bits(&b.height));
        assert_eq!(bits(&a.mountain_mask), bits(&b.mountain_mask));
    }

    #[test]
    fn valley_floor_is_mostly_buildable_and_ringed_by_mountains() {
        let params = ValleyParams::default();
        for seed in [1, 123_456] {
            let map = ValleyMap::generate(seed, params.clone());
            let stats = map.floor_stats();
            assert!(
                stats.floor_area_km2 > 2.0,
                "seed {seed}: floor {:.2} km²",
                stats.floor_area_km2
            );
            assert!(
                stats.buildable_share > 0.3,
                "seed {seed}: buildable {:.2}",
                stats.buildable_share
            );

            let peak = map.height.cells().iter().fold(f32::MIN, |a, &b| a.max(b)) as f64;
            assert!(
                peak > params.snowline_y,
                "seed {seed}: peak {peak:.0} below snowline"
            );
            assert!(map.height_at(DVec2::ZERO) < params.floor_y + params.hills_height_m);
        }
    }

    #[test]
    fn sea_on_the_outlet_side_and_mountains_elsewhere_continue_past_the_map() {
        let params = ValleyParams::default();
        let map = ValleyMap::generate(123_456, params.clone());
        let toward_sea = map.shape.outlet_direction;
        let side = toward_sea.perp();

        for distance in [1900.0, 5000.0, 20_000.0] {
            let sea = map.height_at(toward_sea * distance);
            assert!(
                sea < params.sea_level_y,
                "{distance} m towards the sea: {sea:.0}"
            );

            for direction in [-toward_sea, side, -side] {
                let mean_height = (-4..=4)
                    .map(|i| {
                        map.height_at(direction * distance + direction.perp() * (i as f64 * 150.0))
                    })
                    .sum::<f64>()
                    / 9.0;
                assert!(
                    mean_height > params.floor_y + params.mountain_base_m,
                    "{distance} m towards {direction}: {mean_height:.0}"
                );
            }
        }
    }
}
