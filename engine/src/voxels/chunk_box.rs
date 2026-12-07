use glam::IVec3;

use crate::voxels::coord::ChunkPos;

/// An axis-aligned box of chunk positions. `min` and `max` are inclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChunkBox {
    pub min: IVec3,
    pub max: IVec3,
}

impl ChunkBox {
    pub fn around(center: ChunkPos, horizontal_radius: i32, vertical_radius: i32) -> Self {
        let radius = IVec3::new(horizontal_radius, vertical_radius, horizontal_radius);
        Self {
            min: center.0 - radius,
            max: center.0 + radius,
        }
    }

    pub fn contains(&self, pos: ChunkPos) -> bool {
        pos.0.cmpge(self.min).all() && pos.0.cmple(self.max).all()
    }

    pub fn intersects(&self, other: &ChunkBox) -> bool {
        self.min.cmple(other.max).all() && other.min.cmple(self.max).all()
    }

    pub fn volume(&self) -> usize {
        let size = (self.max - self.min + 1).max(IVec3::ZERO);
        size.x as usize * size.y as usize * size.z as usize
    }

    pub fn for_each(&self, mut f: impl FnMut(ChunkPos)) {
        for x in self.min.x..=self.max.x {
            for y in self.min.y..=self.max.y {
                for z in self.min.z..=self.max.z {
                    f(ChunkPos::new(x, y, z));
                }
            }
        }
    }

    /// Visits every position in `self` that is not in `other`, each exactly once.
    pub fn for_each_not_in(&self, other: &ChunkBox, mut f: impl FnMut(ChunkPos)) {
        if !self.intersects(other) {
            self.for_each(f);
            return;
        }

        // Peel off the slabs outside `other` one axis at a time; what remains is inside `other`
        let mut remaining = *self;
        for axis in 0..3 {
            if remaining.min[axis] < other.min[axis] {
                let mut slab = remaining;
                slab.max[axis] = other.min[axis] - 1;
                slab.for_each(&mut f);
                remaining.min[axis] = other.min[axis];
            }
            if remaining.max[axis] > other.max[axis] {
                let mut slab = remaining;
                slab.min[axis] = other.max[axis] + 1;
                slab.for_each(&mut f);
                remaining.max[axis] = other.max[axis];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    fn positions_not_in(a: &ChunkBox, b: &ChunkBox) -> Vec<ChunkPos> {
        let mut positions = Vec::new();
        a.for_each_not_in(b, |pos| positions.push(pos));
        positions
    }

    #[test]
    fn test_for_each_not_in_visits_exactly_the_difference() {
        let a = ChunkBox::around(ChunkPos::new(0, 0, 0), 3, 2);
        for offset in [
            IVec3::new(1, 0, 0),
            IVec3::new(-2, 1, 0),
            IVec3::new(1, -1, 3),
            IVec3::new(0, 0, 0),
            IVec3::new(6, 4, -6),
        ] {
            let b = ChunkBox::around(ChunkPos(offset), 3, 2);
            let positions = positions_not_in(&a, &b);
            let unique: HashSet<ChunkPos> = positions.iter().copied().collect();
            assert_eq!(unique.len(), positions.len(), "duplicates for {offset}");

            let mut expected = HashSet::new();
            a.for_each(|pos| {
                if !b.contains(pos) {
                    expected.insert(pos);
                }
            });
            assert_eq!(unique, expected, "wrong difference for {offset}");
        }
    }

    #[test]
    fn test_for_each_not_in_disjoint_visits_everything() {
        let a = ChunkBox::around(ChunkPos::new(0, 0, 0), 1, 1);
        let b = ChunkBox::around(ChunkPos::new(10, 0, 0), 1, 1);
        assert_eq!(positions_not_in(&a, &b).len(), a.volume());
    }
}
