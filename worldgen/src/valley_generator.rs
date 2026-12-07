use std::sync::Arc;

use engine::{
    assets::blocks::BlockDatabaseSlim,
    voxels::{
        chunk::{CHUNK_SIZE, ChunkData, IChunkRenderState},
        coord::{ChunkPos, ColumnPos, LocalPos},
        unpacked_chunk::UnpackedChunk,
        voxel::Voxel,
    },
    world::World,
    worldgen::{WorldGenerator, column::ColumnCache},
};
use glam::{DVec2, IVec2};
use noise::SuperSimplex;

use crate::{
    noise_fns::{fbm, lerp, smoothstep},
    params::ValleyParams,
    surface::{Surface, SurfaceRules},
    trees::{CANOPY_RADIUS, TREE_TOP_ABOVE_GROUND, TreeCandidate, place_trees},
    valley_map::ValleyMap,
};

/// Margin of columns sampled around each chunk column. Trees need the ground and slope up to the
/// canopy radius outside the chunk, and slopes need one more cell beyond that.
const COLUMN_PADDING: i32 = CANOPY_RADIUS + 1;
const PADDED_SIZE: usize = CHUNK_SIZE as usize + 2 * COLUMN_PADDING as usize;
const PADDED_CELLS: usize = PADDED_SIZE * PADDED_SIZE;

const FOREST_WAVELENGTH_M: f64 = 400.0;

pub struct ValleyWorldGenerator {
    seed: u32,
    map: Arc<ValleyMap>,
    surface_rules: SurfaceRules,
    detail: SuperSimplex,
    forest: SuperSimplex,
    columns: ColumnCache<ValleyColumn>,
}

struct ValleyColumn {
    /// Voxel y of the topmost solid voxel, over the padded area in Z->X order.
    ground: [i32; PADDED_CELLS],
    slope: [f32; PADDED_CELLS],
    surface: [Surface; PADDED_CELLS],
    min_ground: i32,
    max_ground: i32,
}

impl ValleyColumn {
    /// `x` and `z` are offsets from the column origin, and may reach into the padding.
    #[inline(always)]
    fn index(x: i32, z: i32) -> usize {
        debug_assert!((-COLUMN_PADDING..CHUNK_SIZE as i32 + COLUMN_PADDING).contains(&x));
        debug_assert!((-COLUMN_PADDING..CHUNK_SIZE as i32 + COLUMN_PADDING).contains(&z));
        (z + COLUMN_PADDING) as usize * PADDED_SIZE + (x + COLUMN_PADDING) as usize
    }
}

/// The voxel at `world_y` in a column whose topmost solid voxel is at `ground`.
fn column_voxel(ground: i32, surface: Surface, water_top: i32, world_y: i32) -> Voxel {
    let (subsurface, depth) = surface.subsurface();
    if world_y > ground {
        if world_y <= water_top {
            Voxel::WATER
        } else {
            Voxel::AIR
        }
    } else if world_y == ground {
        surface.top_voxel()
    } else if world_y > ground - depth {
        subsurface
    } else {
        Voxel::STONE
    }
}

impl ValleyWorldGenerator {
    pub fn with_params(seed: u32, params: ValleyParams) -> Self {
        Self::from_map(seed, Arc::new(ValleyMap::generate(seed, params)))
    }

    pub fn from_map(seed: u32, map: Arc<ValleyMap>) -> Self {
        Self {
            seed,
            surface_rules: SurfaceRules::new(seed, map.params.clone()),
            map,
            detail: SuperSimplex::new(seed.wrapping_add(6)),
            forest: SuperSimplex::new(seed.wrapping_add(8)),
            columns: ColumnCache::default(),
        }
    }

    pub fn map(&self) -> &Arc<ValleyMap> {
        &self.map
    }

    fn params(&self) -> &ValleyParams {
        &self.map.params
    }

    /// The highest voxel y filled with sea water.
    fn water_top(&self) -> i32 {
        self.params().sea_level_y.floor() as i32 - 1
    }

    /// Fine terrain height at world xz: the map's height plus small-scale detail.
    fn height_at(&self, world: DVec2) -> (f64, f64) {
        let params = self.params();
        let mountain_mask = self.map.mountain_mask_at(world);
        let detail_amplitude = lerp(
            params.floor_detail_m,
            params.mountain_detail_m,
            mountain_mask,
        );
        let detail = fbm(&self.detail, world / params.detail_wavelength_m, 2) * detail_amplitude;
        (self.map.height_at(world) + detail, mountain_mask)
    }

    #[profiling::function]
    fn generate_column(&self, pos: ColumnPos) -> ValleyColumn {
        let origin = pos.origin();
        let world_xz = |x: i32, z: i32| (origin + IVec2::new(x, z)).as_dvec2();
        let range = -COLUMN_PADDING..CHUNK_SIZE as i32 + COLUMN_PADDING;

        let mut height = [0.0f64; PADDED_CELLS];
        let mut mountain_mask = [0.0f64; PADDED_CELLS];
        for z in range.clone() {
            for x in range.clone() {
                let index = ValleyColumn::index(x, z);
                (height[index], mountain_mask[index]) = self.height_at(world_xz(x, z));
            }
        }

        let mut column = ValleyColumn {
            ground: [0; PADDED_CELLS],
            slope: [0.0; PADDED_CELLS],
            surface: [Surface::Grass; PADDED_CELLS],
            min_ground: i32::MAX,
            max_ground: i32::MIN,
        };
        let clamp = |v: i32| v.clamp(range.start, range.end - 1);
        for z in range.clone() {
            for x in range.clone() {
                let index = ValleyColumn::index(x, z);
                let h = |x: i32, z: i32| height[ValleyColumn::index(clamp(x), clamp(z))];
                let dx = (h(x + 1, z) - h(x - 1, z)) / (clamp(x + 1) - clamp(x - 1)) as f64;
                let dz = (h(x, z + 1) - h(x, z - 1)) / (clamp(z + 1) - clamp(z - 1)) as f64;
                let slope = (dx * dx + dz * dz).sqrt();

                let ground = height[index].floor() as i32;
                column.ground[index] = ground;
                column.slope[index] = slope as f32;
                column.surface[index] = self.surface_rules.classify(
                    world_xz(x, z),
                    height[index],
                    slope,
                    mountain_mask[index],
                );
                column.min_ground = column.min_ground.min(ground);
                column.max_ground = column.max_ground.max(ground);
            }
        }
        column
    }

    fn tree_ground(
        &self,
        column: &ValleyColumn,
        origin: IVec2,
        tree: &TreeCandidate,
    ) -> Option<i32> {
        let local = tree.position - origin;
        let index = ValleyColumn::index(local.x, local.y);
        let ground = column.ground[index];
        let params = self.params();
        if column.surface[index] != Surface::Grass
            || ground as f64 >= params.treeline_y
            || column.slope[index] as f64 >= params.tree_max_slope
        {
            return None;
        }
        let forest = fbm(
            &self.forest,
            tree.position.as_dvec2() / FOREST_WAVELENGTH_M,
            3,
        );
        let density = 0.03 + 0.9 * smoothstep(-0.1, 0.4, forest);
        (tree.roll < density).then_some(ground)
    }
}

impl WorldGenerator for ValleyWorldGenerator {
    fn new(seed: u32) -> Self {
        Self::with_params(seed, ValleyParams::default())
    }

    #[profiling::function]
    fn generate_chunk(&self, chunk_pos: ChunkPos) -> ChunkData {
        let column_pos = chunk_pos.column();
        let column = self
            .columns
            .get_or_generate(column_pos, || self.generate_column(column_pos));

        let min_y = chunk_pos.origin().0.y;
        let max_y = min_y + CHUNK_SIZE as i32 - 1;
        let water_top = self.water_top();
        if min_y > column.max_ground + TREE_TOP_ABOVE_GROUND && min_y > water_top {
            return ChunkData::Solid(Voxel::AIR);
        }
        if min_y > column.max_ground && max_y <= water_top {
            return ChunkData::Solid(Voxel::WATER);
        }
        if max_y <= column.min_ground - Surface::MAX_DEPTH {
            return ChunkData::Solid(Voxel::STONE);
        }

        let mut chunk = UnpackedChunk::new();
        for x in 0..CHUNK_SIZE {
            for z in 0..CHUNK_SIZE {
                let index = ValleyColumn::index(x as i32, z as i32);
                let ground = column.ground[index];
                let surface = column.surface[index];
                let top = ground.max(water_top).min(max_y);

                for world_y in min_y..=top {
                    let voxel = column_voxel(ground, surface, water_top, world_y);
                    chunk.set_voxel(LocalPos::new(x, (world_y - min_y) as u8, z), voxel);
                }
            }
        }

        let origin = column_pos.origin();
        place_trees(self.seed, &mut chunk, chunk_pos, |tree| {
            self.tree_ground(&column, origin, tree)
        });

        ChunkData::from(chunk)
    }

    fn retain_near(&self, level: u8, center: ColumnPos, distance: u32) {
        if level == 0 {
            self.columns.retain_near(center, distance);
        }
    }
}

pub fn generate_valley_world<T: IChunkRenderState>(
    db: Arc<BlockDatabaseSlim>,
    render_context: T::Context,
) -> World<T> {
    World::from_generator(ValleyWorldGenerator::new(123_456), db, render_context)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every chunk's voxels match a per-column recomputation, including the solid early-outs.
    #[test]
    fn chunks_follow_column_layers() {
        let generator = ValleyWorldGenerator::new(123_456);

        for (cx, cz) in [
            (0, 0),
            (-40, 25),
            (90, -90),
            (200, 0),
            (0, 200),
            (-200, 0),
            (0, -200),
        ] {
            let column_pos = ColumnPos::new(cx, cz);
            let column = generator.generate_column(column_pos);
            let lowest_chunk = (column.min_ground - 2 * CHUNK_SIZE as i32).div_euclid(16);
            let highest_chunk = (column.max_ground + 2 * CHUNK_SIZE as i32).div_euclid(16);

            for cy in lowest_chunk..=highest_chunk {
                let chunk_pos = ChunkPos::new(cx, cy, cz);
                let data = generator.generate_chunk(chunk_pos);
                let origin = chunk_pos.origin().0;

                for x in 0..CHUNK_SIZE {
                    for z in 0..CHUNK_SIZE {
                        let index = ValleyColumn::index(x as i32, z as i32);
                        let ground = column.ground[index];
                        let surface = column.surface[index];
                        for y in 0..CHUNK_SIZE {
                            let world_y = origin.y + y as i32;
                            let expected =
                                column_voxel(ground, surface, generator.water_top(), world_y);
                            let actual = data.get_voxel(LocalPos::new(x, y, z)).unwrap();
                            let is_tree =
                                actual == Voxel::TREE_TRUNK || actual == Voxel::TREE_LEAVES;
                            assert!(
                                actual == expected || (expected == Voxel::AIR && is_tree),
                                "chunk {chunk_pos:?} local ({x}, {y}, {z}): {actual:?} != {expected:?}"
                            );
                        }
                    }
                }
            }
        }
    }
}
