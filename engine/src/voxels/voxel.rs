use bitfield_struct::bitfield;

use crate::assets::blocks::BlockTypeId;

#[bitfield(u16, hash = true)]
#[derive(PartialEq, Eq)]
pub struct Voxel {
    #[bits(12)]
    pub block_type: u16,
    #[bits(4)]
    pub metadata: u8,
}

impl Voxel {
    pub const fn from_type(block_type: u16) -> Self {
        let mut voxel = Voxel::new();
        voxel.set_block_type(block_type);
        voxel
    }

    pub const fn from_type_metadata(block_type: u16, metadata: u8) -> Self {
        let mut voxel = Voxel::new();
        voxel.set_block_type(block_type);
        voxel.set_metadata(metadata);
        voxel
    }

    pub const AIR: Voxel = Voxel::new();
    pub const GRASS: Voxel = Voxel::from_type(1);
    pub const DIRT: Voxel = Voxel::from_type(2);
    pub const GOLD: Voxel = Voxel::from_type(3);
    pub const TREE_TRUNK: Voxel = Voxel::from_type(4);
    pub const TREE_LEAVES: Voxel = Voxel::from_type(5);
    pub const STONE: Voxel = Voxel::from_type(6);
    pub const MOUNTAIN_ROCK: Voxel = Voxel::from_type(7);
    pub const GRAVEL: Voxel = Voxel::from_type(8);
    pub const SNOW: Voxel = Voxel::from_type(9);
    pub const SNOWY_GRASS: Voxel = Voxel::from_type(10);
    pub const WATER: Voxel = Voxel::from_type(11);
    pub const SAND: Voxel = Voxel::from_type(12);

    pub const fn block_type_id(&self) -> BlockTypeId {
        BlockTypeId(self.block_type())
    }

    pub const fn is_solid(&self) -> bool {
        self.block_type() != Self::AIR.block_type()
    }
}
