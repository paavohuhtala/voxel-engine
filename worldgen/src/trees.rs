use engine::voxels::{
    chunk::CHUNK_SIZE,
    coord::{ChunkPos, LocalPos},
    unpacked_chunk::UnpackedChunk,
    voxel::Voxel,
};
use glam::{IVec2, IVec3, Vec3Swizzles};

use crate::noise_fns::hash_u64;

// One tree candidate per TREE_CELL_SIZE² cell, at least TREE_CELL_MARGIN voxels from the cell's edges.
const TREE_CELL_SIZE: i32 = 16;
const TREE_CELL_MARGIN: i32 = 4;
const TREE_HEIGHT: i32 = 8;
pub const CANOPY_RADIUS: i32 = 3;
/// How far above the ground a tree reaches: the trunk, plus one layer of leaves above it.
pub const TREE_TOP_ABOVE_GROUND: i32 = TREE_HEIGHT + 1;

pub struct TreeCandidate {
    pub position: IVec2,
    /// Uniform in [0, 1); the tree grows where this is below the local forest density.
    pub roll: f64,
}

fn tree_candidate(seed: u32, cell: IVec2) -> TreeCandidate {
    let key = (seed as u64) << 32 ^ hash_u64((cell.x as u32 as u64) << 32 | cell.y as u32 as u64);
    let hash = hash_u64(key);

    let range = (TREE_CELL_SIZE - 2 * TREE_CELL_MARGIN) as u64;
    let offset = IVec2::new(
        (hash % range) as i32 + TREE_CELL_MARGIN,
        ((hash >> 32) % range) as i32 + TREE_CELL_MARGIN,
    );
    TreeCandidate {
        position: cell * TREE_CELL_SIZE + offset,
        roll: (hash >> 48) as f64 / 65536.0,
    }
}

/// Places every tree that reaches into the chunk. `ground_for_tree` gets the trunk's world xz and
/// returns its ground height if a tree may grow there. Positions depend only on world coordinates,
/// so trees crossing chunk borders come out the same on both sides.
pub fn place_trees(
    seed: u32,
    chunk: &mut UnpackedChunk,
    chunk_pos: ChunkPos,
    ground_for_tree: impl Fn(&TreeCandidate) -> Option<i32>,
) {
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
            let candidate = tree_candidate(seed, IVec2::new(cell_x, cell_z));
            let tree = candidate.position;
            let local_xz = tree - origin.xz();
            if local_xz.cmplt(IVec2::splat(-CANOPY_RADIUS)).any()
                || local_xz.cmpge(IVec2::splat(size + CANOPY_RADIUS)).any()
            {
                continue;
            }
            let Some(ground) = ground_for_tree(&candidate) else {
                continue;
            };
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
