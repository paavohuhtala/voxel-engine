use std::sync::{Arc, OnceLock};

use dashmap::DashMap;
use glam::IVec2;

use crate::voxels::{chunk::CHUNK_SIZE, coord::ColumnPos};

/// Extra margin (in voxels) of heights stored around each column, so features such as tree canopies
/// can spill across column borders without sampling noise again.
pub const COLUMN_PADDING: i32 = 3;

const PADDED_SIZE: usize = CHUNK_SIZE as usize + 2 * COLUMN_PADDING as usize;

/// Terrain heights for one column of chunks, shared by every chunk stacked in it.
pub struct ColumnData {
    /// Heights over the padded area, in Z->X order.
    heights: [i32; PADDED_SIZE * PADDED_SIZE],
    /// Lowest height over the padded area.
    pub min_height: i32,
    /// Highest height over the padded area.
    pub max_height: i32,
}

impl ColumnData {
    /// Samples `height_at` (world x, z) over the column at `pos` and its padding.
    pub fn generate(pos: ColumnPos, height_at: impl Fn(IVec2) -> i32) -> Self {
        let origin = pos.origin();
        let mut heights = [0; PADDED_SIZE * PADDED_SIZE];
        let mut min_height = i32::MAX;
        let mut max_height = i32::MIN;

        for z in -COLUMN_PADDING..CHUNK_SIZE as i32 + COLUMN_PADDING {
            for x in -COLUMN_PADDING..CHUNK_SIZE as i32 + COLUMN_PADDING {
                let height = height_at(origin + IVec2::new(x, z));
                heights[Self::index(x, z)] = height;
                min_height = min_height.min(height);
                max_height = max_height.max(height);
            }
        }

        ColumnData {
            heights,
            min_height,
            max_height,
        }
    }

    /// `x` and `z` are offsets from the column origin, and may reach into the padding.
    #[inline(always)]
    pub fn height(&self, x: i32, z: i32) -> i32 {
        self.heights[Self::index(x, z)]
    }

    #[inline(always)]
    fn index(x: i32, z: i32) -> usize {
        debug_assert!((-COLUMN_PADDING..CHUNK_SIZE as i32 + COLUMN_PADDING).contains(&x));
        debug_assert!((-COLUMN_PADDING..CHUNK_SIZE as i32 + COLUMN_PADDING).contains(&z));
        (z + COLUMN_PADDING) as usize * PADDED_SIZE + (x + COLUMN_PADDING) as usize
    }
}

/// Column data shared between loader workers, generated on first use.
pub struct ColumnCache<T = ColumnData> {
    columns: DashMap<ColumnPos, Arc<OnceLock<Arc<T>>>, ahash::RandomState>,
}

impl<T> Default for ColumnCache<T> {
    fn default() -> Self {
        Self {
            columns: DashMap::default(),
        }
    }
}

impl<T> ColumnCache<T> {
    /// Returns the column at `pos`, generating it with `init` if needed.
    /// Concurrent callers for the same column wait for one generation instead of repeating it.
    pub fn get_or_generate(&self, pos: ColumnPos, init: impl FnOnce() -> T) -> Arc<T> {
        // Clone the cell out so the shard lock isn't held while generating.
        let cell = self.columns.entry(pos).or_default().clone();
        cell.get_or_init(|| Arc::new(init())).clone()
    }

    /// Drops columns further than `distance` (Chebyshev, in chunks) from `center`.
    pub fn retain_near(&self, center: ColumnPos, distance: u32) {
        self.columns
            .retain(|pos, _| pos.0.chebyshev_distance(center.0) <= distance);
    }
}
