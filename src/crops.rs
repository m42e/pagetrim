//! Crop areas in files: those saved by the user, and those remembered for every document.
//!
//! The files are plain text:
//!
//! ```text
//! pagetrim-crops 1
//! type odd-even
//! area 1 60 50 400 600
//! ```
//!
//! An area has the number of its group followed by x, y, width and height in points.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io;
use std::path::{Path, PathBuf};

use crate::geometry::Area;
use crate::page_group::GroupType;
use crate::pdf::write_file;

pub const EXTENSION: &str = "crops";
const HEADER: &str = "pagetrim-crops";
const VERSION: &str = "1";
const TYPES: [(GroupType, &str); 3] = [
    (GroupType::All, "all"),
    (GroupType::OddEven, "odd-even"),
    (GroupType::Individual, "individual"),
];

/// The crop areas of a whole document.
#[derive(Clone, Debug, PartialEq)]
pub struct Crops {
    pub group_type: GroupType,
    /// By zero-based index of the group. Groups without areas are left out.
    pub areas: BTreeMap<usize, Vec<Area>>,
}

fn type_name(group_type: GroupType) -> &'static str {
    TYPES.iter().find(|(t, _)| *t == group_type).map_or("", |(_, name)| name)
}

impl Crops {
    pub fn read(file: &Path) -> Result<Self, String> {
        let bytes = std::fs::read(file).map_err(|error| error.to_string())?;
        let text = std::str::from_utf8(&bytes).map_err(|_| "This is not a file with crops.")?;
        Self::parse(text)
    }

    pub fn write(&self, file: &Path) -> io::Result<()> {
        write_file(file, self.serialize().as_bytes())
    }

    fn serialize(&self) -> String {
        let mut text = format!("{HEADER} {VERSION}\ntype {}\n", type_name(self.group_type));
        for (group, areas) in &self.areas {
            for Area { x, y, w, h } in areas {
                let _ = writeln!(text, "area {} {x} {y} {w} {h}", group + 1);
            }
        }
        text
    }

    fn parse(text: &str) -> Result<Self, String> {
        let mut lines = text.lines().map(|line| line.split_whitespace().collect::<Vec<_>>());
        match lines.next().as_deref() {
            Some([HEADER, VERSION]) => {}
            Some([HEADER, ..]) => return Err("The file is of a newer version.".into()),
            _ => return Err("This is not a file with crops.".into()),
        }
        let mut group_type = None;
        let mut areas = BTreeMap::<usize, Vec<Area>>::new();
        for (index, line) in lines.enumerate() {
            let error = || format!("Line {} is invalid.", index + 2);
            match line.as_slice() {
                [] => {}
                ["type", name] => {
                    let found = TYPES.iter().find(|(_, n)| n == name).ok_or_else(error)?;
                    group_type = Some(found.0);
                }
                ["area", group, numbers @ ..] => {
                    let group: usize = group.parse().map_err(|_| error())?;
                    let group = group.checked_sub(1).ok_or_else(error)?;
                    let numbers: Result<Vec<i32>, _> = numbers.iter().map(|n| n.parse()).collect();
                    match numbers.map_err(|_| error())?[..] {
                        [x, y, w @ (1..), h @ (1..)] => {
                            areas.entry(group).or_default().push(Area::new(x, y, w, h));
                        }
                        _ => return Err(error()),
                    }
                }
                _ => return Err(error()),
            }
        }
        let group_type = group_type.ok_or("The type is missing.")?;
        Ok(Self { group_type, areas })
    }
}

/// Remembers the crop areas of every document. Documents are told apart by a fingerprint of their
/// contents, so that they can be moved and renamed, and no names are stored.
pub struct CropStore {
    /// Nothing is stored without.
    directory: Option<PathBuf>,
}

impl CropStore {
    pub fn new(directory: Option<PathBuf>) -> Self {
        Self { directory }
    }

    /// Every way to group the pages has areas of its own.
    fn file(&self, fingerprint: &str, group_type: GroupType) -> Option<PathBuf> {
        let name = format!("{fingerprint}-{}.{EXTENSION}", type_name(group_type));
        Some(self.directory.as_ref()?.join(name))
    }

    pub fn load(&self, fingerprint: &str, group_type: GroupType) -> Option<Crops> {
        let crops = Crops::read(&self.file(fingerprint, group_type)?).ok()?;
        (crops.group_type == group_type && !crops.areas.is_empty()).then_some(crops)
    }

    /// How the pages were grouped when areas were last changed.
    pub fn last_group_type(&self, fingerprint: &str) -> Option<GroupType> {
        let types = TYPES.iter().filter_map(|&(group_type, _)| {
            self.load(fingerprint, group_type)?;
            let metadata = std::fs::metadata(self.file(fingerprint, group_type)?).ok()?;
            Some((metadata.modified().ok()?, group_type))
        });
        types.max_by_key(|(modified, _)| *modified).map(|(_, group_type)| group_type)
    }

    pub fn save(&self, fingerprint: &str, crops: &Crops) -> io::Result<()> {
        let Some(file) = self.file(fingerprint, crops.group_type) else { return Ok(()) };
        if crops.areas.is_empty() {
            return match std::fs::remove_file(file) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            };
        }
        if let Some(directory) = &self.directory {
            std::fs::create_dir_all(directory)?;
        }
        crops.write(&file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        for (group_type, _) in TYPES {
            let areas = BTreeMap::from([
                (0, vec![Area::new(1, 2, 3, 4), Area::new(0, 0, 600, 800)]),
                (41, vec![Area::new(5, 6, 7, 8)]),
            ]);
            let crops = Crops { group_type, areas };
            assert_eq!(Crops::parse(&crops.serialize()), Ok(crops));
        }
    }

    #[test]
    fn invalid_files_are_rejected() {
        let valid = "pagetrim-crops 1\r\ntype all\r\n\r\narea 1 -2 3 4 5\r\n";
        assert_eq!(Crops::parse(valid).unwrap().areas[&0], [Area::new(-2, 3, 4, 5)]);
        for (from, to) in [
            ("crops 1", "crops 2"),
            ("pagetrim", "x"),
            ("type all", ""),
            ("all", "none"),
            ("area 1", "area 0"),
            (" 5", ""),
            (" 5", " 0"),
            (" 5", " 5 6"),
            (" 5", " 99999999999"),
            ("area", "circle"),
        ] {
            assert!(Crops::parse(&valid.replacen(from, to, 1)).is_err(), "{from} -> {to}");
        }
        assert!(Crops::parse("").is_err());
    }
}
