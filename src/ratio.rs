//! Aspect ratios that crop areas can be held to, such as those of the screens of readers.

use crate::geometry::Area;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ratio {
    w: i32,
    h: i32,
}

/// `value` * `numerator` / `denominator`, rounded.
fn scale(value: i32, numerator: i32, denominator: i32) -> i32 {
    (f64::from(value) * f64::from(numerator) / f64::from(denominator)).round() as i32
}

impl Ratio {
    pub const fn new(w: i32, h: i32) -> Self {
        Self { w, h }
    }

    /// The width that belongs to a height.
    pub fn width(self, height: i32) -> i32 {
        scale(height, self.w, self.h)
    }

    /// The height that belongs to a width.
    pub fn height(self, width: i32) -> i32 {
        scale(width, self.h, self.w)
    }

    /// The largest size that fits into another one.
    pub fn within(self, w: i32, h: i32) -> (i32, i32) {
        let height = self.height(w);
        if height <= h { (w, height) } else { (self.width(h).min(w), h) }
    }

    /// The smallest size that covers another one.
    pub fn covering(self, w: i32, h: i32) -> (i32, i32) {
        let height = self.height(w);
        if height >= h { (w, height) } else { (self.width(h).max(w), h) }
    }

    /// Whether an area has this ratio, as far as whole numbers allow.
    pub fn matches(self, area: Area) -> bool {
        (self.height(area.w) - area.h).abs() <= 1 || (self.width(area.h) - area.w).abs() <= 1
    }
}

pub struct Preset {
    pub name: &'static str,
    /// In pixels, or whatever is common. The orientation is upright.
    pub width: i32,
    pub height: i32,
}

const fn preset(name: &'static str, width: i32, height: i32) -> Preset {
    Preset { name, width, height }
}

/// The names are stored in the settings.
pub const PRESETS: [(&str, &[Preset]); 4] = [
    (
        "E-readers",
        &[
            preset("Kindle", 1072, 1448),
            preset("Kindle Paperwhite", 1272, 1696),
            preset("Kindle Colorsoft", 1264, 1680),
            preset("Kindle Scribe", 1860, 2480),
            preset("Kobo Libra", 1264, 1680),
            preset("reMarkable", 1620, 2160),
        ],
    ),
    ("Phones", &[preset("iPhone", 1206, 2622), preset("Android phone", 9, 20)]),
    (
        "Tablets",
        &[
            preset("iPad, iPad Air 11\u{2033}", 1640, 2360),
            preset("iPad Pro 11\u{2033}", 1668, 2420),
            preset("iPad Air, Pro 13\u{2033}", 2064, 2752),
            preset("iPad mini", 1488, 2266),
        ],
    ),
    (
        "Other",
        &[
            preset("A4", 210, 297),
            preset("US Letter", 17, 22),
            preset("Square", 1, 1),
            preset("3:4", 3, 4),
            preset("2:3", 2, 3),
            preset("9:16", 9, 16),
        ],
    ),
];

/// The shape chosen for crop areas; any if there is no preset.
#[derive(Clone, Copy, Default)]
pub struct Shape {
    pub preset: Option<&'static Preset>,
    pub landscape: bool,
}

impl Shape {
    pub fn named(name: &str, landscape: bool) -> Self {
        let mut presets = PRESETS.iter().flat_map(|(_, presets)| presets.iter());
        Self { preset: presets.find(|preset| preset.name == name), landscape }
    }

    pub fn name(&self) -> Option<&'static str> {
        self.preset.map(|preset| preset.name)
    }

    pub fn ratio(&self) -> Option<Ratio> {
        self.preset.map(|preset| match self.landscape {
            true => Ratio::new(preset.height, preset.width),
            false => Ratio::new(preset.width, preset.height),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        let ratio = Ratio::new(3, 4);
        assert_eq!(ratio.within(300, 1000), (300, 400));
        assert_eq!(ratio.within(1000, 400), (300, 400));
        assert_eq!(ratio.covering(300, 100), (300, 400));
        assert_eq!(ratio.covering(100, 400), (300, 400));
        assert!(ratio.matches(Area::new(5, 5, 100, 133)));
        assert!(!ratio.matches(Area::new(5, 5, 100, 130)));
    }

    #[test]
    fn presets_are_upright_and_have_unique_names() {
        let all: Vec<_> = PRESETS.iter().flat_map(|(_, presets)| presets.iter()).collect();
        for preset in &all {
            assert!(preset.width <= preset.height, "{}", preset.name);
            assert_eq!(all.iter().filter(|other| other.name == preset.name).count(), 1);
            let shape = Shape::named(preset.name, true);
            assert_eq!(shape.ratio(), Some(Ratio::new(preset.height, preset.width)));
        }
        assert_eq!(Shape::named("unknown", false).ratio(), None);
    }
}
