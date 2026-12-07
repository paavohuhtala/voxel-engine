use std::ops::RangeInclusive;

use crate::voxels::{
    chunk::ChunkData,
    coord::{ChunkPos, ColumnPos},
    voxel::Voxel,
};

pub trait WorldGenerator: Send + Sync + 'static {
    fn new(seed: u32) -> Self
    where
        Self: Sized;
    fn generate_chunk(&self, chunk_pos: ChunkPos) -> ChunkData;

    /// The chunk rows of a level `level` column that contain anything visible, including side faces
    /// toward lower neighboring columns. Rows below the range must be solid and rows above it air.
    /// `None` makes the loader fall back to a range around the camera.
    fn column_chunk_range(&self, _column: ColumnPos, _level: u8) -> Option<RangeInclusive<i32>> {
        None
    }

    /// Generates a chunk of a coarser level (`level` >= 1), where each voxel covers 2^level blocks per axis.
    /// `pos` is in units of that level's chunks.
    fn generate_lod_chunk(&self, _pos: ChunkPos, _level: u8) -> ChunkData {
        ChunkData::Solid(Voxel::AIR)
    }

    /// Called by the chunk loader when the camera enters a new chunk. Generators that cache data
    /// can drop what lies further than `distance` columns (Chebyshev) from `center` on `level`.
    fn retain_near(&self, _level: u8, _center: ColumnPos, _distance: u32) {}
}
