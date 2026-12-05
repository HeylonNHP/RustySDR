//! The waterfall picture kept between updates, so that only new rows need colouring
//! (answers CR to CT). It knows how to scroll, not how to colour.
//!
//! There are two buffers because the window still holds the one it is showing, and writing to
//! that one would make `slint` copy all of it first. The other was let go when the window took
//! the newer picture, so it is written and the two change places.

use slint::{Rgb8Pixel, SharedPixelBuffer};

/// Everything the colour of an old row depends on, apart from the row itself. A picture whose
/// look has changed is coloured again in full, so anything new that affects the colours must
/// be added here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Look {
    pub(crate) map: usize,
    /// The bottom of the scale and its height in decibels, as bits, to be compared exactly.
    pub(crate) floor: u32,
    pub(crate) range: u32,
    /// How many times the history has been thrown away.
    pub(crate) cleared: u64,
}

/// What the buffer last handed out shows.
#[derive(Debug, Clone, Copy)]
struct Painted {
    look: Look,
    rows_added: u64,
}

pub(crate) struct Canvas {
    front: SharedPixelBuffer<Rgb8Pixel>,
    spare: SharedPixelBuffer<Rgb8Pixel>,
    painted: Option<Painted>,
    /// Rows coloured by the last update.
    #[cfg(test)]
    pub(crate) rows_painted: usize,
}

impl Default for Canvas {
    /// Holding no picture and no memory.
    fn default() -> Self {
        Self {
            front: SharedPixelBuffer::new(0, 0),
            spare: SharedPixelBuffer::new(0, 0),
            painted: None,
            #[cfg(test)]
            rows_painted: 0,
        }
    }
}

impl std::fmt::Debug for Canvas {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The pixels would be of no use to anyone.
        f.debug_struct("Canvas")
            .field("width", &self.front.width())
            .field("height", &self.front.height())
            .field("painted", &self.painted)
            .finish_non_exhaustive()
    }
}

impl Canvas {
    /// The picture, newest row at the top. `rows_added` counts every row there has ever been,
    /// and `paint` colours the row that is the given number from the top.
    pub(crate) fn update(
        &mut self,
        (width, height): (usize, usize),
        look: Look,
        rows_added: u64,
        mut paint: impl FnMut(usize, &mut [Rgb8Pixel]),
    ) -> SharedPixelBuffer<Rgb8Pixel> {
        let size = (width as u32, height as u32);
        let sized =
            |buffer: &SharedPixelBuffer<Rgb8Pixel>| (buffer.width(), buffer.height()) == size;
        // The rows that are new since the picture in `front`, if the rest of it still holds.
        let new_rows = self
            .painted
            .filter(|painted| painted.look == look && sized(&self.front))
            .map(|painted| {
                usize::try_from(rows_added.saturating_sub(painted.rows_added)).unwrap_or(usize::MAX)
            });
        #[cfg(test)]
        {
            self.rows_painted = 0;
        }
        if new_rows == Some(0) {
            return self.front.clone();
        }
        if !sized(&self.spare) {
            self.spare = SharedPixelBuffer::new(size.0, size.1);
        }
        let new_rows = new_rows.map_or(height, |rows| rows.min(height));
        let pixels = self.spare.make_mut_slice();
        // The rows that are still right move down to make room.
        let kept = (height - new_rows) * width;
        if kept > 0 {
            pixels[new_rows * width..].copy_from_slice(&self.front.as_slice()[..kept]);
        }
        if width > 0 {
            for (row, out) in pixels.chunks_exact_mut(width).take(new_rows).enumerate() {
                paint(row, out);
                #[cfg(test)]
                {
                    self.rows_painted += 1;
                }
            }
        }
        std::mem::swap(&mut self.front, &mut self.spare);
        self.painted = Some(Painted { look, rows_added });
        self.front.clone()
    }
}
