//! Groups of pages that are cropped together.

use crate::geometry::Area;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GroupType {
    OddEven,
    All,
    Individual,
}

impl GroupType {
    /// The number used in the settings file.
    pub fn code(self) -> &'static str {
        match self {
            Self::OddEven => "0",
            Self::All => "1",
            Self::Individual => "2",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        [Self::OddEven, Self::All, Self::Individual]
            .into_iter()
            .find(|t| t.code() == code.trim())
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PageGroup {
    pub name: String,
    /// Zero-based page indices, ascending and never empty.
    pub pages: Vec<usize>,
    /// Crop areas, in the order in which they become pages.
    pub areas: Vec<Area>,
}

impl PageGroup {
    fn new(name: impl Into<String>, pages: Vec<usize>) -> Self {
        Self { name: name.into(), pages, areas: Vec::new() }
    }

    pub fn create(group_type: GroupType, page_count: usize) -> Vec<Self> {
        let mut groups = match group_type {
            GroupType::All => vec![Self::new("All pages", (0..page_count).collect())],
            GroupType::OddEven => vec![
                Self::new("Odd pages", (0..page_count).step_by(2).collect()),
                Self::new("Even pages", (1..page_count).step_by(2).collect()),
            ],
            GroupType::Individual => (0..page_count)
                .map(|i| Self::new(format!("Page {}", i + 1), vec![i]))
                .collect(),
        };
        groups.retain(|g| !g.pages.is_empty());
        groups
    }

    pub fn is_stack(&self) -> bool {
        self.pages.len() > 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pages(group_type: GroupType, count: usize) -> Vec<Vec<usize>> {
        PageGroup::create(group_type, count).into_iter().map(|g| g.pages).collect()
    }

    #[test]
    fn grouping() {
        assert_eq!(pages(GroupType::All, 3), [vec![0, 1, 2]]);
        assert_eq!(pages(GroupType::OddEven, 5), [vec![0, 2, 4], vec![1, 3]]);
        assert_eq!(pages(GroupType::Individual, 2), [vec![0], vec![1]]);
        // There is no even page, hence no group for them.
        assert_eq!(pages(GroupType::OddEven, 1), [vec![0]]);
    }

    #[test]
    fn codes_round_trip() {
        for t in [GroupType::OddEven, GroupType::All, GroupType::Individual] {
            assert_eq!(GroupType::from_code(t.code()), Some(t));
        }
        assert_eq!(GroupType::from_code("7"), None);
    }
}
