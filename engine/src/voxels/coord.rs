use std::ops::{Add, Sub};

use glam::{IVec2, IVec3, U8Vec3, Vec3};

use crate::{
    math::{aabb::AABB, axis::Axis},
    voxels::{
        chunk::{CHUNK_SIZE, CHUNK_SIZE_LOG2},
        face::Face,
    },
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
/// A position of a voxel within a chunk
pub struct LocalPos(pub U8Vec3);

impl LocalPos {
    #[inline(always)]
    pub fn new(x: u8, y: u8, z: u8) -> Self {
        if x >= CHUNK_SIZE || y >= CHUNK_SIZE || z >= CHUNK_SIZE {
            panic!("ChunkSpaceCoord out of bounds: ({}, {}, {})", x, y, z);
        }
        LocalPos(U8Vec3 { x, y, z })
    }

    #[inline(always)]
    pub fn offset(&self, face: Face) -> Option<LocalPos> {
        let offset = face.to_ivec3();
        let new_pos = self.0.as_ivec3() + offset;

        if new_pos.x < 0
            || new_pos.y < 0
            || new_pos.z < 0
            || new_pos.x >= CHUNK_SIZE as i32
            || new_pos.y >= CHUNK_SIZE as i32
            || new_pos.z >= CHUNK_SIZE as i32
        {
            None
        } else {
            Some(LocalPos(new_pos.as_u8vec3()))
        }
    }

    #[inline(always)]
    pub fn x(&self) -> u8 {
        self.0.x
    }

    #[inline(always)]
    pub fn y(&self) -> u8 {
        self.0.y
    }

    #[inline(always)]
    pub fn z(&self) -> u8 {
        self.0.z
    }

    #[inline(always)]
    pub fn to_chunk_data_index(&self) -> usize {
        let chunk_size = CHUNK_SIZE as usize;
        // Y->Z->X ordering
        self.0.y as usize * chunk_size * chunk_size
            + self.0.z as usize * chunk_size
            + self.0.x as usize
    }
}

impl From<U8Vec3> for LocalPos {
    fn from(value: U8Vec3) -> Self {
        LocalPos::new(value.x, value.y, value.z)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
/// Coordinates identifying a chunk in chunk space (world coordinates divided by chunk size and floored)
pub struct ChunkPos(pub IVec3);

impl ChunkPos {
    #[inline(always)]
    pub fn new(x: i32, y: i32, z: i32) -> Self {
        ChunkPos(IVec3 { x, y, z })
    }

    #[inline(always)]
    pub fn x(&self) -> i32 {
        self.0.x
    }

    #[inline(always)]
    pub fn y(&self) -> i32 {
        self.0.y
    }

    #[inline(always)]
    pub fn z(&self) -> i32 {
        self.0.z
    }

    #[inline(always)]
    pub fn origin(&self) -> WorldPos {
        WorldPos(self.0 * IVec3::splat(CHUNK_SIZE as i32))
    }

    #[inline(always)]
    pub fn center(&self) -> Vec3 {
        let origin = self.origin().0.as_vec3();
        origin + Vec3::splat((CHUNK_SIZE as f32) / 2.0)
    }

    #[inline(always)]
    pub fn get_neighbor(&self, face: Face) -> ChunkPos {
        let offset = face.to_ivec3();
        ChunkPos(self.0 + offset)
    }

    pub fn get_neighbors(&self) -> [ChunkPos; 6] {
        [
            self.get_neighbor(Face::Top),
            self.get_neighbor(Face::Bottom),
            self.get_neighbor(Face::Left),
            self.get_neighbor(Face::Right),
            self.get_neighbor(Face::Front),
            self.get_neighbor(Face::Back),
        ]
    }

    pub fn get_aabb(&self) -> AABB {
        let min = self.origin().0;
        let max = min + IVec3::splat(CHUNK_SIZE as i32);
        AABB::new(min.as_vec3(), max.as_vec3())
    }

    /// The column of chunks this chunk belongs to.
    #[inline(always)]
    pub fn column(&self) -> ColumnPos {
        ColumnPos::new(self.0.x, self.0.z)
    }
}

impl Sub for ChunkPos {
    type Output = ChunkPos;

    #[inline(always)]
    fn sub(self, other: ChunkPos) -> ChunkPos {
        ChunkPos(self.0 - other.0)
    }
}

impl Add for ChunkPos {
    type Output = ChunkPos;

    #[inline(always)]
    fn add(self, other: ChunkPos) -> ChunkPos {
        ChunkPos(self.0 + other.0)
    }
}

impl From<IVec3> for ChunkPos {
    fn from(value: IVec3) -> Self {
        ChunkPos(value)
    }
}

/// Identifies a chunk of one level of detail. A level `k` chunk covers 2^k times as many blocks per axis
/// as a level 0 chunk, and `pos` is in units of level `k` chunks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ChunkKey {
    pub level: u8,
    pub pos: ChunkPos,
}

impl ChunkKey {
    #[inline(always)]
    pub fn new(level: u8, pos: ChunkPos) -> Self {
        ChunkKey { level, pos }
    }

    #[inline(always)]
    pub fn level0(pos: ChunkPos) -> Self {
        ChunkKey { level: 0, pos }
    }

    #[inline(always)]
    pub fn get_neighbor(&self, face: Face) -> ChunkKey {
        ChunkKey {
            level: self.level,
            pos: self.pos.get_neighbor(face),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
/// Identifies a vertical column of chunks: chunk-space x and z, stored in the vector's `x` and `y`.
pub struct ColumnPos(pub IVec2);

impl ColumnPos {
    #[inline(always)]
    pub fn new(x: i32, z: i32) -> Self {
        ColumnPos(IVec2 { x, y: z })
    }

    #[inline(always)]
    pub fn x(&self) -> i32 {
        self.0.x
    }

    #[inline(always)]
    pub fn z(&self) -> i32 {
        self.0.y
    }

    /// World-space x and z of the column's minimum corner.
    #[inline(always)]
    pub fn origin(&self) -> IVec2 {
        self.0 * IVec2::splat(CHUNK_SIZE as i32)
    }
}

/// A position of a voxel in world space
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct WorldPos(pub IVec3);

impl WorldPos {
    #[inline(always)]
    pub fn new(x: i32, y: i32, z: i32) -> Self {
        WorldPos(IVec3 { x, y, z })
    }

    #[inline(always)]
    pub fn to_chunk_pos(&self) -> ChunkPos {
        // For some reason glam's div_euclid doesn't get inlined properly here - so let's do it manually
        let x = self.0.x >> CHUNK_SIZE_LOG2;
        let y = self.0.y >> CHUNK_SIZE_LOG2;
        let z = self.0.z >> CHUNK_SIZE_LOG2;
        ChunkPos::new(x, y, z)
    }

    #[inline(always)]
    pub fn to_local_pos(&self) -> LocalPos {
        // Same problem with inlining here
        const MASK: i32 = (CHUNK_SIZE as i32) - 1;
        let x = (self.0.x & MASK) as u8;
        let y = (self.0.y & MASK) as u8;
        let z = (self.0.z & MASK) as u8;
        LocalPos::new(x, y, z)
    }

    #[inline(always)]
    pub fn from_chunk_and_voxel(chunk_coord: ChunkPos, voxel_coord: LocalPos) -> Self {
        chunk_coord.origin() + WorldPos(voxel_coord.0.as_ivec3())
    }

    #[inline(always)]
    pub const fn get_axis(&self, axis: Axis) -> i32 {
        match axis {
            Axis::X => self.0.x,
            Axis::Y => self.0.y,
            Axis::Z => self.0.z,
        }
    }
}

impl From<IVec3> for WorldPos {
    fn from(value: IVec3) -> Self {
        WorldPos(value)
    }
}

impl From<[i32; 3]> for WorldPos {
    fn from(value: [i32; 3]) -> Self {
        WorldPos(IVec3::from(value))
    }
}

impl From<WorldPos> for [i32; 3] {
    fn from(value: WorldPos) -> Self {
        [value.0.x, value.0.y, value.0.z]
    }
}

impl Add for WorldPos {
    type Output = WorldPos;

    #[inline(always)]
    fn add(self, other: WorldPos) -> WorldPos {
        WorldPos(self.0 + other.0)
    }
}

impl Sub for WorldPos {
    type Output = WorldPos;

    #[inline(always)]
    fn sub(self, other: WorldPos) -> WorldPos {
        WorldPos(self.0 - other.0)
    }
}

impl Add<LocalPos> for WorldPos {
    type Output = WorldPos;

    #[inline(always)]
    fn add(self, other: LocalPos) -> WorldPos {
        WorldPos(self.0 + other.0.as_ivec3())
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WorldPosF(pub Vec3);

impl From<WorldPosF> for Vec3 {
    fn from(value: WorldPosF) -> Self {
        value.0
    }
}

impl From<Vec3> for WorldPosF {
    fn from(value: Vec3) -> Self {
        WorldPosF(value)
    }
}

impl WorldPosF {
    #[inline(always)]
    pub fn to_chunk_pos(&self) -> ChunkPos {
        // Chunk coordinates are computed by dividing by chunk size and flooring.
        // NOTE: `as_ivec3()` truncates toward zero, so we must floor first to
        // handle negative coordinates correctly.
        let converted_pos = (self.0 / Vec3::splat(CHUNK_SIZE as f32)).floor();
        ChunkPos(converted_pos.as_ivec3())
    }

    #[inline(always)]
    pub fn to_local_pos(&self) -> LocalPos {
        let converted_pos = self.0.rem_euclid(Vec3::splat(CHUNK_SIZE as f32)).floor();
        LocalPos(converted_pos.as_u8vec3())
    }
}

#[cfg(test)]
mod world_pos_f_tests {
    use super::*;
    use glam::Vec3;

    #[test]
    fn world_pos_f_to_chunk_pos_floors_correctly() {
        // Positive side
        assert_eq!(
            WorldPosF(Vec3::new(0.0, 0.0, 0.0)).to_chunk_pos(),
            ChunkPos::new(0, 0, 0)
        );
        assert_eq!(
            WorldPosF(Vec3::new(15.999, 0.0, 0.0)).to_chunk_pos(),
            ChunkPos::new(0, 0, 0)
        );
        assert_eq!(
            WorldPosF(Vec3::new(16.0, 0.0, 0.0)).to_chunk_pos(),
            ChunkPos::new(1, 0, 0)
        );

        // Negative side: must floor, not truncate toward zero.
        assert_eq!(
            WorldPosF(Vec3::new(-0.001, 0.0, 0.0)).to_chunk_pos(),
            ChunkPos::new(-1, 0, 0)
        );
        assert_eq!(
            WorldPosF(Vec3::new(-16.0, 0.0, 0.0)).to_chunk_pos(),
            ChunkPos::new(-1, 0, 0)
        );
        assert_eq!(
            WorldPosF(Vec3::new(-16.001, 0.0, 0.0)).to_chunk_pos(),
            ChunkPos::new(-2, 0, 0)
        );
    }

    #[test]
    fn world_pos_f_to_local_pos_handles_negative() {
        // -epsilon wraps to the last voxel of the previous chunk
        assert_eq!(
            WorldPosF(Vec3::new(-0.001, 0.0, 0.0)).to_local_pos(),
            LocalPos::new(15, 0, 0)
        );
        // Exact boundary
        assert_eq!(
            WorldPosF(Vec3::new(-16.0, 0.0, 0.0)).to_local_pos(),
            LocalPos::new(0, 0, 0)
        );
    }
}
