use engine::voxels::voxel::Voxel;
use glam::DVec2;
use noise::SuperSimplex;

use crate::{noise_fns::sample, params::ValleyParams};

const SNOWLINE_JITTER_WAVELENGTH_M: f64 = 200.0;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Surface {
    Grass,
    SnowyGrass,
    Snow,
    Stone,
    MountainRock,
    Scree,
    Sand,
}

impl Surface {
    /// The deepest layer any surface puts over stone.
    pub const MAX_DEPTH: i32 = 4;

    pub fn top_voxel(self) -> Voxel {
        match self {
            Surface::Grass => Voxel::GRASS,
            Surface::SnowyGrass => Voxel::SNOWY_GRASS,
            Surface::Snow => Voxel::SNOW,
            Surface::Stone => Voxel::STONE,
            Surface::MountainRock => Voxel::MOUNTAIN_ROCK,
            Surface::Scree => Voxel::GRAVEL,
            Surface::Sand => Voxel::SAND,
        }
    }

    /// The voxel under the top voxel, and how many voxels deep it goes (top included).
    pub fn subsurface(self) -> (Voxel, i32) {
        match self {
            Surface::Grass | Surface::SnowyGrass => (Voxel::DIRT, 3),
            Surface::Snow | Surface::MountainRock => (Voxel::MOUNTAIN_ROCK, Self::MAX_DEPTH),
            Surface::Stone => (Voxel::STONE, 1),
            Surface::Scree => (Voxel::GRAVEL, 2),
            Surface::Sand => (Voxel::SAND, 3),
        }
    }

    /// Colour for map previews.
    pub fn preview_color(self) -> [u8; 3] {
        match self {
            Surface::Grass => [92, 140, 60],
            Surface::SnowyGrass => [190, 210, 190],
            Surface::Snow => [240, 244, 250],
            Surface::Stone => [128, 128, 124],
            Surface::MountainRock => [88, 86, 92],
            Surface::Scree => [150, 140, 125],
            Surface::Sand => [214, 196, 140],
        }
    }
}

/// Picks the surface material from altitude, slope and the mountain mask.
/// Shared by the chunk stage and map previews.
pub struct SurfaceRules {
    params: ValleyParams,
    snowline_jitter: SuperSimplex,
}

impl SurfaceRules {
    pub fn new(seed: u32, params: ValleyParams) -> Self {
        Self {
            params,
            snowline_jitter: SuperSimplex::new(seed.wrapping_add(7)),
        }
    }

    pub fn classify(&self, world: DVec2, height: f64, slope: f64, mountain_mask: f64) -> Surface {
        let params = &self.params;
        let jitter = sample(&self.snowline_jitter, world / SNOWLINE_JITTER_WAVELENGTH_M);
        let snowline = params.snowline_y + jitter * params.snowline_jitter_m;

        if height > snowline {
            return if slope > params.snow_max_slope {
                Surface::MountainRock
            } else {
                Surface::Snow
            };
        }
        if height < params.sea_level_y + params.beach_height_m && slope <= params.rock_slope {
            return Surface::Sand;
        }
        if slope > params.rock_slope {
            return if mountain_mask > 0.3 {
                Surface::MountainRock
            } else {
                Surface::Stone
            };
        }
        if height > params.treeline_y && slope > params.scree_slope {
            return Surface::Scree;
        }
        if height > snowline - params.snowy_grass_band_m {
            return Surface::SnowyGrass;
        }
        Surface::Grass
    }
}
