use crate::voxels::{chunk::ChunkData, coord::ChunkPos};

pub trait WorldGenerator: Send + Sync + 'static {
    fn new(seed: u32) -> Self
    where
        Self: Sized;
    fn generate_chunk(&self, chunk_pos: ChunkPos) -> ChunkData;

    /// Called by the chunk loader when the camera enters a new chunk. Generators that cache data
    /// can drop what lies further than `distance` chunks (Chebyshev) from `center`.
    fn retain_near(&self, _center: ChunkPos, _distance: u32) {}
}
