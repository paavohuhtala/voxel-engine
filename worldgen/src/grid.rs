use rayon::prelude::*;

/// A square grid of map cells in Z->X order.
pub struct Grid<T> {
    side: usize,
    cells: Vec<T>,
}

impl<T: Copy + Send + Sync> Grid<T> {
    /// Builds the grid in parallel from `cell(x, z)`.
    pub fn from_fn(side: usize, cell: impl Fn(usize, usize) -> T + Sync) -> Self {
        let cells = (0..side * side)
            .into_par_iter()
            .map(|index| cell(index % side, index / side))
            .collect();
        Self { side, cells }
    }

    pub fn side(&self) -> usize {
        self.side
    }

    pub fn cells(&self) -> &[T] {
        &self.cells
    }

    #[inline(always)]
    pub fn get(&self, x: usize, z: usize) -> T {
        self.cells[z * self.side + x]
    }

    /// Cells outside the grid take the value of the nearest edge cell.
    #[inline(always)]
    pub fn get_clamped(&self, x: i64, z: i64) -> T {
        let max = self.side as i64 - 1;
        self.get(x.clamp(0, max) as usize, z.clamp(0, max) as usize)
    }
}
