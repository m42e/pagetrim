//! Integer rectangles in view space: one unit is one PDF point, y grows downwards.

/// Side length of the squares drawn on the corners of the selected area.
pub const HANDLE_SIZE: i32 = 6;
/// Corners react to the pointer a little outside of the drawn handle too.
const HANDLE_REACH: i32 = 5;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

pub fn pt(x: i32, y: i32) -> Point {
    Point { x, y }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

/// A crop area.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Area {
    pub fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    /// The smallest area containing both points.
    pub fn spanning(a: Point, b: Point) -> Self {
        Self::new(
            a.x.min(b.x),
            a.y.min(b.y),
            (a.x - b.x).abs(),
            (a.y - b.y).abs(),
        )
    }

    pub fn right(&self) -> i32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> i32 {
        self.y + self.h
    }

    pub fn contains(&self, p: Point) -> bool {
        p.x >= self.x && p.x < self.right() && p.y >= self.y && p.y < self.bottom()
    }

    pub fn corners(&self) -> [(Corner, Point); 4] {
        [
            (Corner::TopLeft, pt(self.x, self.y)),
            (Corner::TopRight, pt(self.right(), self.y)),
            (Corner::BottomLeft, pt(self.x, self.bottom())),
            (Corner::BottomRight, pt(self.right(), self.bottom())),
        ]
    }

    pub fn corner_at(&self, p: Point) -> Option<Corner> {
        self.corners()
            .into_iter()
            .find(|(_, c)| (c.x - p.x).abs() <= HANDLE_REACH && (c.y - p.y).abs() <= HANDLE_REACH)
            .map(|(corner, _)| corner)
    }

    /// The point that stays put while `corner` is being dragged.
    pub fn anchor_opposite(&self, corner: Corner) -> Point {
        match corner {
            Corner::TopLeft => pt(self.right(), self.bottom()),
            Corner::TopRight => pt(self.x, self.bottom()),
            Corner::BottomLeft => pt(self.right(), self.y),
            Corner::BottomRight => pt(self.x, self.y),
        }
    }

    /// Shrinks and moves the area as far as needed to lie within a `width` x `height` page.
    pub fn fitted(self, width: i32, height: i32) -> Self {
        let w = self.w.clamp(0, width);
        let h = self.h.clamp(0, height);
        Self::new(self.x.clamp(0, width - w), self.y.clamp(0, height - h), w, h)
    }

    pub fn translated(self, dx: i32, dy: i32) -> Self {
        Self::new(self.x + dx, self.y + dy, self.w, self.h)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dragging_any_corner_keeps_the_opposite_one() {
        let area = Area::new(10, 20, 30, 40);
        for (corner, position) in area.corners() {
            assert_eq!(area.corner_at(position), Some(corner));
            assert_eq!(Area::spanning(area.anchor_opposite(corner), position), area);
        }
        assert_eq!(area.corner_at(pt(25, 40)), None);
    }

    #[test]
    fn fitting_moves_before_it_shrinks() {
        assert_eq!(Area::new(90, -5, 20, 20).fitted(100, 100), Area::new(80, 0, 20, 20));
        assert_eq!(Area::new(5, 5, 200, 10).fitted(100, 100), Area::new(0, 5, 100, 10));
    }
}
