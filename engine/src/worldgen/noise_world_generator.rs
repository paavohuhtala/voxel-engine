use std::{ops::RangeInclusive, sync::Arc};

use glam::{DVec2, IVec2, IVec3, Vec3Swizzles};
use noise::{NoiseFn, SuperSimplex};

use crate::{
    assets::blocks::BlockDatabaseSlim,
    voxels::{
        chunk::{CHUNK_SIZE, ChunkData, IChunkRenderState},
        coord::{ChunkPos, ColumnPos, LocalPos},
        unpacked_chunk::UnpackedChunk,
        voxel::Voxel,
    },
    world::World,
    worldgen::{
        column::{COLUMN_PADDING, ColumnCache, ColumnData},
        world_generator::WorldGenerator,
    },
};

const SEA_LEVEL: f64 = 28.0;

// Larger values -> smaller features (higher frequency). These are in 1/voxel.
const CONTINENT_FREQ: f64 = 1.0 / 2048.0;
const PLAINS_MASK_FREQ: f64 = 1.0 / 4096.0;
const HILLS_FREQ: f64 = 1.0 / 768.0;
const DETAIL_FREQ: f64 = 1.0 / 128.0;

const CONTINENT_AMP: f64 = 32.0;
const HILLS_AMP: f64 = 64.0;
const PLAINS_DETAIL_AMP: f64 = 2.0;
const HILL_DETAIL_AMP: f64 = 4.0;

// Trees: one per TREE_CELL_SIZE² cell, placed at least TREE_CELL_MARGIN voxels from the cell's edges.
const TREE_CELL_SIZE: i32 = 16;
const TREE_CELL_MARGIN: i32 = 4;
const TREE_HEIGHT: i32 = 8;
const CANOPY_RADIUS: i32 = 3;
/// How far above the ground a tree reaches: the trunk, plus one layer of leaves above it.
const TREE_TOP_ABOVE_GROUND: i32 = TREE_HEIGHT + 1;

// Trees in neighboring columns can reach into a chunk by up to the canopy radius,
// so their base heights must be available from the column's padding.
const _: () = assert!(CANOPY_RADIUS <= COLUMN_PADDING);

pub struct NoiseWorldGenerator {
    seed: u32,
    noise: SuperSimplex,
    columns: ColumnCache,
}

fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}

fn smoothstep(edge0: f64, edge1: f64, x: f64) -> f64 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn fbm(noise: &SuperSimplex, mut p: DVec2, octaves: usize, lacunarity: f64, gain: f64) -> f64 {
    let mut sum = 0.0;
    let mut amp = 1.0;
    let mut norm = 0.0;

    for _ in 0..octaves {
        sum += noise.get(p.to_array()) * amp;
        norm += amp;
        amp *= gain;
        p *= lacunarity;
    }

    if norm > 0.0 { sum / norm } else { 0.0 }
}

/// Terrain surface height at world-space (x, z).
fn terrain_height(noise: &SuperSimplex, world_xz: IVec2) -> i32 {
    let world_xz = world_xz.as_dvec2();

    // Broad-scale base height.
    let continent = fbm(noise, world_xz * CONTINENT_FREQ, 4, 2.0, 8.0);
    let mut height_f = SEA_LEVEL + continent * CONTINENT_AMP;

    // Low-frequency mask that decides where plains tend to appear.
    // 1.0 = plains, 0.0 = hilly.
    let plains_raw = noise.get((world_xz * PLAINS_MASK_FREQ).to_array()) * 0.5 + 0.5;
    let plains = smoothstep(0.55, 0.75, plains_raw);
    let hilliness = 1.0 - plains;

    // Hills: only add positive noise so hills appear in patches.
    let hills_n = fbm(noise, world_xz * HILLS_FREQ, 5, 2.0, 0.5);
    let hills = hills_n.max(0.0).powf(2.0) * HILLS_AMP;
    height_f += hills * hilliness;

    // Detail: very small in plains, a bit more in hills.
    let detail_n = noise.get((world_xz * DETAIL_FREQ).to_array());
    let detail_amp = lerp(PLAINS_DETAIL_AMP, HILL_DETAIL_AMP, hilliness);
    height_f += detail_n * detail_amp;

    height_f.round() as i32
}

/// SplitMix64 finalizer: a fast, stable hash for deterministic placement.
fn hash_u64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// World-space (x, z) of the tree trunk in the given tree cell.
fn tree_position(seed: u32, cell: IVec2) -> IVec2 {
    let key = (seed as u64) << 32 ^ hash_u64((cell.x as u32 as u64) << 32 | cell.y as u32 as u64);
    let hash = hash_u64(key);

    let range = (TREE_CELL_SIZE - 2 * TREE_CELL_MARGIN) as u64;
    let offset = IVec2::new(
        (hash % range) as i32 + TREE_CELL_MARGIN,
        ((hash >> 32) % range) as i32 + TREE_CELL_MARGIN,
    );
    cell * TREE_CELL_SIZE + offset
}

/// Places trunks and canopies of all trees that reach into the chunk. Tree positions and base heights
/// depend only on world coordinates, so trees crossing chunk borders come out the same on both sides.
fn place_trees(seed: u32, chunk: &mut UnpackedChunk, chunk_pos: ChunkPos, column: &ColumnData) {
    let origin = chunk_pos.origin().0;
    let size = CHUNK_SIZE as i32;
    let to_local = |world: IVec3| -> Option<LocalPos> {
        let local = world - origin;
        (local.cmpge(IVec3::ZERO).all() && local.cmplt(IVec3::splat(size)).all())
            .then(|| LocalPos(local.as_u8vec3()))
    };

    let min_cell = (origin.xz() - CANOPY_RADIUS).div_euclid(IVec2::splat(TREE_CELL_SIZE));
    let max_cell =
        (origin.xz() + size - 1 + CANOPY_RADIUS).div_euclid(IVec2::splat(TREE_CELL_SIZE));

    for cell_x in min_cell.x..=max_cell.x {
        for cell_z in min_cell.y..=max_cell.y {
            let tree = tree_position(seed, IVec2::new(cell_x, cell_z));
            let local_xz = tree - origin.xz();
            if local_xz.cmplt(IVec2::splat(-CANOPY_RADIUS)).any()
                || local_xz.cmpge(IVec2::splat(size + CANOPY_RADIUS)).any()
            {
                continue;
            }

            let ground = column.height(local_xz.x, local_xz.y);
            let trunk_top = ground + TREE_HEIGHT;

            for y in ground + 1..=trunk_top {
                if let Some(pos) = to_local(IVec3::new(tree.x, y, tree.y)) {
                    chunk.set_voxel(pos, Voxel::TREE_TRUNK);
                }
            }

            // Layered canopy around the top of the trunk. Leaves only replace air.
            for dy in -3..=1 {
                let radius: i32 = match dy {
                    -1 => 3,
                    0 | -2 => 2,
                    _ => 1,
                };
                for dx in -radius..=radius {
                    for dz in -radius..=radius {
                        // Trim the corners of the lower layers for a less boxy canopy.
                        if dy <= -1 && dx.abs() == radius && dz.abs() == radius {
                            continue;
                        }
                        let world = IVec3::new(tree.x + dx, trunk_top + dy, tree.y + dz);
                        if let Some(pos) = to_local(world)
                            && chunk.get_voxel(pos) == Some(Voxel::AIR)
                        {
                            chunk.set_voxel(pos, Voxel::TREE_LEAVES);
                        }
                    }
                }
            }
        }
    }
}

impl NoiseWorldGenerator {
    fn column(&self, pos: ColumnPos) -> Arc<ColumnData> {
        self.columns.get_or_generate(pos, || {
            ColumnData::generate(pos, |world_xz| terrain_height(&self.noise, world_xz))
        })
    }
}

impl WorldGenerator for NoiseWorldGenerator {
    fn new(seed: u32) -> Self {
        Self {
            seed,
            noise: SuperSimplex::new(seed),
            columns: ColumnCache::default(),
        }
    }

    #[profiling::function]
    fn generate_chunk(&self, chunk_pos: ChunkPos) -> ChunkData {
        let column = self.column(chunk_pos.column());

        let min_y = chunk_pos.origin().0.y;
        let max_y = min_y + CHUNK_SIZE as i32 - 1;

        // Chunks entirely above the terrain and trees, or below the terrain, need no per-voxel work.
        if min_y > column.max_height + TREE_TOP_ABOVE_GROUND {
            return ChunkData::Solid(Voxel::AIR);
        }
        if max_y < column.min_height {
            return ChunkData::Solid(Voxel::DIRT);
        }

        let mut chunk = UnpackedChunk::new();

        for x in 0..CHUNK_SIZE {
            for z in 0..CHUNK_SIZE {
                let height = column.height(x as i32, z as i32);

                for y in 0..CHUNK_SIZE {
                    let world_y = min_y + y as i32;

                    let voxel = if world_y < height {
                        Voxel::DIRT
                    } else if world_y == height {
                        Voxel::GRASS
                    } else {
                        Voxel::AIR
                    };

                    if voxel != Voxel::AIR {
                        chunk.set_voxel(LocalPos::new(x, y, z), voxel);
                    }
                }
            }
        }

        place_trees(self.seed, &mut chunk, chunk_pos, &column);

        ChunkData::from(chunk)
    }

    fn column_chunk_range(&self, column_pos: ColumnPos, level: u8) -> Option<RangeInclusive<i32>> {
        if level > 0 {
            return None;
        }
        let column = self.column(column_pos);
        // The padded heights cover the neighboring columns' edges, so side faces are included
        let lowest = column.min_height.div_euclid(CHUNK_SIZE as i32);
        let highest = (column.max_height + TREE_TOP_ABOVE_GROUND).div_euclid(CHUNK_SIZE as i32);
        Some(lowest..=highest)
    }

    fn retain_near(&self, level: u8, center: ColumnPos, distance: u32) {
        if level == 0 {
            self.columns.retain_near(center, distance);
        }
    }
}

#[allow(unused)]
pub fn generate_noise_world<T: IChunkRenderState>(
    db: Arc<BlockDatabaseSlim>,
    render_context: T::Context,
) -> World<T> {
    World::from_generator(NoiseWorldGenerator::new(123_456), db, render_context)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Chunks built from the cached column (including the solid early-outs) match
    /// voxels computed straight from the height function. Trees may only replace air.
    #[test]
    fn chunks_match_terrain_height() {
        let generator = NoiseWorldGenerator::new(123_456);

        for (cx, cz) in [(0, 0), (-3, 7), (40, -12)] {
            for cy in -4..10 {
                let chunk_pos = ChunkPos::new(cx, cy, cz);
                let data = generator.generate_chunk(chunk_pos);
                let origin = chunk_pos.origin().0;

                for x in 0..CHUNK_SIZE {
                    for z in 0..CHUNK_SIZE {
                        let height = terrain_height(
                            &generator.noise,
                            IVec2::new(origin.x + x as i32, origin.z + z as i32),
                        );
                        for y in 0..CHUNK_SIZE {
                            let world_y = origin.y + y as i32;
                            let expected = if world_y < height {
                                Voxel::DIRT
                            } else if world_y == height {
                                Voxel::GRASS
                            } else {
                                Voxel::AIR
                            };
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
