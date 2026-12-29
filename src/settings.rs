//! Persistent settings.
//!
//! They live in `~/pagetrim/pagetrim.properties`, in the Java properties format.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io;
use std::path::{Path, PathBuf};

use crate::page_group::GroupType;
use crate::ratio::Shape;

const LAST_DIRECTORY: &str = "lastFile";
const LAST_GROUP_TYPE: &str = "lastStackType";
const LAST_STACKED_VIEW: &str = "lastCreateStackedView";
const LAST_SHOW_ADVANCED: &str = "lastShowAdvancedOpenOptions";
const LAST_SHAPE: &str = "lastShape";
const LAST_LANDSCAPE: &str = "lastShapeLandscape";
const DEFAULT_GROUP_TYPE: &str = "defaultStackType";
const DEFAULT_STACKED_VIEW: &str = "defaultCreateStackedView";
const DEFAULT_SHOW_ADVANCED: &str = "defaultShowAdvancedOpenOptions";

/// The state Java calls `MAXIMIZED_BOTH`.
const MAXIMIZED: &str = "6";

/// How to open a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OpenOptions {
    pub group_type: GroupType,
    pub stacked_view: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindowState {
    pub position: Option<[f32; 2]>,
    pub size: [f32; 2],
    pub maximized: bool,
}

pub struct Settings {
    file: Option<PathBuf>,
    values: BTreeMap<String, String>,
}

impl Settings {
    /// Reads the settings of the current user.
    pub fn load_default() -> Self {
        match std::env::home_dir() {
            Some(home) => Self::load(home.join("pagetrim").join("pagetrim.properties")),
            None => Self::in_memory(),
        }
    }

    pub fn load(file: PathBuf) -> Self {
        let values = std::fs::read(&file).map(|bytes| parse(&bytes)).unwrap_or_default();
        Self { file: Some(file), values }
    }

    /// Settings that are never stored.
    pub fn in_memory() -> Self {
        Self { file: None, values: BTreeMap::new() }
    }

    pub fn save(&self) -> io::Result<()> {
        let Some(file) = &self.file else { return Ok(()) };
        if let Some(directory) = file.parent() {
            std::fs::create_dir_all(directory)?;
        }
        std::fs::write(file, serialize(&self.values))
    }

    /// Where to keep the crop areas of documents.
    pub fn crops_directory(&self) -> Option<PathBuf> {
        Some(self.file.as_ref()?.with_file_name("crops"))
    }

    fn get(&self, key: &str) -> Option<&str> {
        self.values.get(key).map(String::as_str)
    }

    fn set(&mut self, key: &str, value: impl ToString) {
        self.values.insert(key.to_owned(), value.to_string());
    }

    fn flag(&self, key: &str) -> Option<bool> {
        self.get(key).map(|v| v.trim().eq_ignore_ascii_case("true"))
    }

    fn number(&self, key: &str) -> Option<f32> {
        self.get(key)?.trim().parse::<i32>().ok().map(|n| n as f32)
    }

    /// The options for files given on the command line.
    pub fn default_open_options(&self) -> OpenOptions {
        OpenOptions {
            group_type: self
                .get(DEFAULT_GROUP_TYPE)
                .and_then(GroupType::from_code)
                .unwrap_or(GroupType::Individual),
            stacked_view: self.flag(DEFAULT_STACKED_VIEW).unwrap_or(true),
        }
    }

    /// The options used last, which the open dialog starts with.
    pub fn last_open_options(&self) -> OpenOptions {
        let default = self.default_open_options();
        OpenOptions {
            group_type: self
                .get(LAST_GROUP_TYPE)
                .and_then(GroupType::from_code)
                .unwrap_or(default.group_type),
            stacked_view: self.flag(LAST_STACKED_VIEW).unwrap_or(default.stacked_view),
        }
    }

    pub fn set_last_open_options(&mut self, options: OpenOptions) {
        self.set(LAST_GROUP_TYPE, options.group_type.code());
        self.set(LAST_STACKED_VIEW, options.stacked_view);
    }

    pub fn show_advanced(&self) -> bool {
        self.flag(LAST_SHOW_ADVANCED).or(self.flag(DEFAULT_SHOW_ADVANCED)).unwrap_or(false)
    }

    pub fn set_show_advanced(&mut self, show: bool) {
        self.set(LAST_SHOW_ADVANCED, show);
    }

    pub fn shape(&self) -> Shape {
        let landscape = self.flag(LAST_LANDSCAPE).unwrap_or(false);
        Shape::named(self.get(LAST_SHAPE).unwrap_or_default(), landscape)
    }

    pub fn set_shape(&mut self, shape: Shape) {
        self.set(LAST_SHAPE, shape.name().unwrap_or_default());
        self.set(LAST_LANDSCAPE, shape.landscape);
    }

    pub fn last_directory(&self) -> Option<PathBuf> {
        self.get(LAST_DIRECTORY).map(PathBuf::from).filter(|p| p.is_dir())
    }

    pub fn set_last_directory(&mut self, directory: &Path) {
        self.set(LAST_DIRECTORY, directory.display());
    }

    pub fn window(&self) -> WindowState {
        let size = |key, default| self.number(key).filter(|v| *v >= 200.0).unwrap_or(default);
        WindowState {
            position: self.number("x").zip(self.number("y")).map(|(x, y)| [x, y]),
            size: [size("w", 800.0), size("h", 600.0)],
            maximized: self.get("ext").is_none_or(|v| v.trim() == MAXIMIZED),
        }
    }

    pub fn set_window(&mut self, window: WindowState) {
        if let Some([x, y]) = window.position {
            self.set("x", x.round() as i32);
            self.set("y", y.round() as i32);
        }
        self.set("w", window.size[0].round() as i32);
        self.set("h", window.size[1].round() as i32);
        self.set("ext", if window.maximized { MAXIMIZED } else { "0" });
    }
}

/// Parses the Java properties format, which is encoded in ISO 8859-1.
fn parse(bytes: &[u8]) -> BTreeMap<String, String> {
    let text: String = bytes.iter().map(|&b| b as char).collect();
    let mut lines = text.split(['\n', '\r']);
    let mut values = BTreeMap::new();
    while let Some(line) = lines.next() {
        let mut line = line.trim_start_matches([' ', '\t', '\x0c']).to_owned();
        if line.is_empty() || line.starts_with(['#', '!']) {
            continue;
        }
        // An odd number of backslashes at the end continues the line.
        while line.chars().rev().take_while(|c| *c == '\\').count() % 2 == 1 {
            line.pop();
            match lines.next() {
                Some(next) => line.push_str(next.trim_start_matches([' ', '\t', '\x0c'])),
                None => break,
            }
        }
        let mut escaped = false;
        let end = line
            .find(|c: char| {
                let separator = !escaped && matches!(c, '=' | ':' | ' ' | '\t' | '\x0c');
                escaped = !escaped && c == '\\';
                separator
            })
            .unwrap_or(line.len());
        let (key, value) = line.split_at(end);
        let value = value.trim_start_matches([' ', '\t', '\x0c']);
        let value = value.strip_prefix(['=', ':']).unwrap_or(value);
        let value = value.trim_start_matches([' ', '\t', '\x0c']);
        values.insert(unescape(key), unescape(value));
    }
    values
}

fn unescape(text: &str) -> String {
    // Escapes denote UTF-16 code units, so surrogate pairs must be joined.
    let mut units: Vec<u16> = Vec::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        let c = if c != '\\' {
            c
        } else {
            match chars.next() {
                Some('t') => '\t',
                Some('n') => '\n',
                Some('r') => '\r',
                Some('f') => '\x0c',
                Some('u') => {
                    let digits: String = chars.by_ref().take(4).collect();
                    units.push(u16::from_str_radix(&digits, 16).unwrap_or(0xfffd));
                    continue;
                }
                Some(other) => other,
                None => break,
            }
        };
        units.extend(c.encode_utf16(&mut [0; 2]).iter());
    }
    String::from_utf16_lossy(&units)
}

fn serialize(values: &BTreeMap<String, String>) -> String {
    let mut out = String::new();
    for (key, value) in values {
        escape(key, true, &mut out);
        out.push('=');
        escape(value, false, &mut out);
        out.push('\n');
    }
    out
}

fn escape(text: &str, is_key: bool, out: &mut String) {
    for (i, c) in text.chars().enumerate() {
        match c {
            ' ' if is_key || i == 0 => out.push_str("\\ "),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\x0c' => out.push_str("\\f"),
            '\\' | '=' | ':' | '#' | '!' => out.extend(['\\', c]),
            ' '..='~' => out.push(c),
            _ => {
                for unit in c.encode_utf16(&mut [0; 2]) {
                    let _ = write!(out, "\\u{unit:04X}");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_java_wrote() {
        let text = b"#Mon Aug 28 23:15:20 CEST 2023\n\
            lastFile=C\\:\\\\B\\u00FCcher\\\\neu = alt\r\n\
            lastStackType=0\nlastCreateStackedView=false\nw=1024\nh=100\nx=-5\ny=30\next=0\n\
            long : one \\\n   two\n! comment\nempty\n";
        let settings = Settings { file: None, values: parse(text) };
        assert_eq!(settings.get(LAST_DIRECTORY), Some("C:\\B\u{fc}cher\\neu = alt"));
        assert_eq!(settings.get("long"), Some("one two"));
        assert_eq!(settings.get("empty"), Some(""));
        assert_eq!(
            settings.last_open_options(),
            OpenOptions { group_type: GroupType::OddEven, stacked_view: false }
        );
        assert_eq!(
            settings.window(),
            WindowState { position: Some([-5.0, 30.0]), size: [1024.0, 600.0], maximized: false }
        );
    }

    #[test]
    fn round_trip() {
        let mut values = BTreeMap::new();
        values.insert("a key:=".to_owned(), " leading \\ and trailing ".to_owned());
        values.insert("#x".to_owned(), "/Users/me/\u{1f4c4} \u{e4}\n\t!".to_owned());
        let text = serialize(&values);
        assert!(text.is_ascii());
        assert_eq!(parse(text.as_bytes()), values);
    }

    #[test]
    fn defaults() {
        let settings = Settings::in_memory();
        assert_eq!(
            settings.last_open_options(),
            OpenOptions { group_type: GroupType::Individual, stacked_view: true }
        );
        assert!(!settings.show_advanced());
        assert!(settings.window().maximized);
        assert!(settings.shape().ratio().is_none());
    }

    #[test]
    fn the_shape_is_remembered() {
        for name in ["Kindle", "iPad Pro 11\u{2033}"] {
            let mut settings = Settings::in_memory();
            settings.set_shape(Shape::named(name, true));
            let values = parse(serialize(&settings.values).as_bytes());
            let shape = Settings { file: None, values }.shape();
            assert_eq!((shape.name(), shape.landscape), (Some(name), true));
        }
    }
}
