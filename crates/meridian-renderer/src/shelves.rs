//! Room in a texture handed out a shelf at a time from the top, for many
//! small pictures drawn into one: glyphs into pages, color glyphs' layers
//! into scratch.

use crate::geometry::{Physical, Point, Size};

#[derive(Debug, Clone)]
pub struct Shelves {
    size: Size<i32, Physical>,
    shelves: Vec<(i32, i32, i32)>,
    bottom: i32,
}

impl Shelves {
    pub fn new(size: Size<i32, Physical>) -> Self {
        Self {
            size,
            shelves: Vec::new(),
            bottom: 0,
        }
    }

    /// How far down the shelves reach.
    pub fn bottom(&self) -> i32 {
        self.bottom
    }

    /// Where something `size` large goes, if anywhere: on the lowest shelf
    /// it fits that wastes no more than a third of its height, or on a
    /// shelf of its own.
    pub fn allocate(&mut self, size: Size<i32, Physical>) -> Option<Point<i32, Physical>> {
        let width = self.size.w;
        let fits = |&(_, height, filled): &(i32, i32, i32)| {
            height >= size.h && height * 2 <= size.h * 3 && filled + size.w <= width
        };
        if let Some(shelf) = self.shelves.iter_mut().find(|shelf| fits(shelf)) {
            let at = Point::from((shelf.2, shelf.0));
            shelf.2 += size.w;
            return Some(at);
        }
        // Rounded up so that pictures of sizes near it share the shelf.
        let height = size
            .h
            .cast_unsigned()
            .next_multiple_of(4)
            .cast_signed()
            .min(self.size.h);
        if self.bottom + height > self.size.h || size.w > width || size.h > self.size.h {
            return None;
        }
        self.shelves.push((self.bottom, height, size.w));
        let at = Point::from((0, self.bottom));
        self.bottom += height;
        Some(at)
    }
}

#[cfg(test)]
mod tests;
