use std::sync::Arc;

use crate::{
    assets::blocks::BlockDatabaseSlim,
    chunk_loader::{ChunkLoader, ChunkLoaderHandle},
    voxels::{
        chunk::{Chunk, IChunkRenderState},
        coord::{ChunkKey, WorldPos},
        voxel::Voxel,
    },
    world_stats::WorldStatistics,
    worldgen::WorldGenerator,
};

pub type WorldChunks = dashmap::DashMap<ChunkKey, Chunk, ahash::RandomState>;

pub struct World<T: IChunkRenderState = ()> {
    pub chunk_loader: ChunkLoaderHandle<T>,
    pub chunks: Arc<WorldChunks>,
    statistics: WorldStatistics,
}

pub enum ChunkEvent {
    Loaded,
    Unloaded,
    FinishedMeshing,
}

impl<T: IChunkRenderState + Send + Sync + 'static> World<T> {
    pub fn from_generator(
        generator: impl WorldGenerator,
        block_database: Arc<BlockDatabaseSlim>,
        render_context: T::Context,
    ) -> Self {
        let chunks = Arc::new(WorldChunks::with_hasher(ahash::RandomState::default()));
        let chunk_loader = ChunkLoader::start(
            Box::new(generator),
            block_database,
            chunks.clone(),
            render_context,
        );

        World {
            chunk_loader,
            chunks,
            statistics: WorldStatistics::new(),
        }
    }

    pub fn set_voxel(&self, position: WorldPos, voxel: Voxel) {
        let key = ChunkKey::level0(position.to_chunk_pos());
        self.chunks.entry(key).and_modify(|chunk| {
            // TODO: Changes to non-existent chunks are silently ignored, is that good?
            // If the chunk hasn't been generated yet, it will be overwritten when generation finishes
            let local_pos = position.to_local_pos();
            chunk.set_voxel(local_pos, voxel);
        });
    }

    pub fn get_voxel(&self, position: WorldPos) -> Option<Voxel> {
        let chunk = self
            .chunks
            .get(&ChunkKey::level0(position.to_chunk_pos()))?;
        let local_pos = position.to_local_pos();
        chunk.get_voxel(local_pos)
    }

    pub fn get_statistics(&self) -> &WorldStatistics {
        &self.statistics
    }

    pub fn update(&mut self) {
        self.statistics.total_chunks = self.chunks.len();
    }
}
