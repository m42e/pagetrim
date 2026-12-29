//! Loading PDF files and writing cropped copies of them.

use std::collections::HashSet;
use std::fmt;
use std::io;
use std::path::Path;

use hayro::hayro_syntax::Pdf;
use lopdf::xref::XrefType;
use lopdf::{Dictionary, Document, LoadOptions, Object, ObjectId, Permissions, dictionary};
use sha2::{Digest, Sha256};

use crate::geometry::Area;
use crate::repair::recover_objects;

const KEYWORD: &str = "Cropped with Pagetrim";
/// Attributes that pages inherit from the nodes of the page tree.
const INHERITABLE: [&[u8]; 4] = [b"Resources", b"MediaBox", b"CropBox", b"Rotate"];
const A4: Bounds = Bounds { x0: 0.0, y0: 0.0, x1: 595.0, y1: 842.0 };

#[derive(Debug)]
pub enum LoadError {
    /// A password is missing or, if one was given, wrong.
    Password,
    /// The document is open to readers only; changing it takes the owner's password.
    OwnerPassword,
    Other(String),
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Password => write!(f, "The password is missing or wrong."),
            Self::OwnerPassword => {
                write!(f, "The PDF is protected against changes. The owner password is required.")
            }
            Self::Other(message) => write!(f, "{message}"),
        }
    }
}

impl From<lopdf::Error> for LoadError {
    fn from(error: lopdf::Error) -> Self {
        match error {
            lopdf::Error::InvalidPassword => Self::Password,
            error => Self::Other(describe(&error)),
        }
    }
}

/// The error including its causes, which lopdf leaves out of its messages.
fn describe(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        let cause_text = cause.to_string();
        if !text.contains(&cause_text) {
            text = format!("{text}: {cause_text}");
        }
        source = cause.source();
    }
    text
}

/// A normalized PDF rectangle in the user space of a page: y grows upwards.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl Bounds {
    fn from_object(object: &Object, doc: &Document) -> Option<Self> {
        let array = doc.dereference(object).ok()?.1.as_array().ok()?;
        let mut v = [0.0; 4];
        if array.len() < 4 {
            return None;
        }
        for (v, object) in v.iter_mut().zip(array) {
            *v = doc.dereference(object).ok()?.1.as_float().ok()?;
        }
        let bounds = Self {
            x0: v[0].min(v[2]),
            y0: v[1].min(v[3]),
            x1: v[0].max(v[2]),
            y1: v[1].max(v[3]),
        };
        (bounds.width() >= 1.0 && bounds.height() >= 1.0).then_some(bounds)
    }

    fn to_object(self) -> Object {
        // Hundredths of a point are precise enough and keep the numbers short.
        [self.x0, self.y0, self.x1, self.y1]
            .map(|v| Object::Real((f64::from(v) * 100.0).round() / 100.0))
            .to_vec()
            .into()
    }

    fn width(&self) -> f32 {
        self.x1 - self.x0
    }

    fn height(&self) -> f32 {
        self.y1 - self.y0
    }
}

#[derive(Clone, Copy, Debug)]
struct PageInfo {
    id: ObjectId,
    media_box: Bounds,
    /// Clockwise, in degrees: 0, 90, 180 or 270.
    rotation: i64,
}

impl PageInfo {
    /// The size at which the page is displayed.
    fn size(&self) -> (f32, f32) {
        let (w, h) = (self.media_box.width(), self.media_box.height());
        if self.rotation % 180 == 0 { (w, h) } else { (h, w) }
    }

    /// Converts a point given relative to the lower left corner of the displayed page.
    fn to_user_space(self, x: f32, y: f32) -> (f32, f32) {
        let (w, h) = (self.media_box.width(), self.media_box.height());
        let (u, v) = match self.rotation {
            90 => (w - y, x),
            180 => (w - x, h - y),
            270 => (y, h - x),
            _ => (x, y),
        };
        (self.media_box.x0 + u, self.media_box.y0 + v)
    }
}

/// A loaded PDF file.
///
/// All pages share one view, which is as large as the largest of them. Smaller ones are placed
/// at its lower left corner.
pub struct SourcePdf {
    /// The document with a flat page tree.
    doc: Document,
    /// The same document, for rendering.
    pdf: Pdf,
    pages: Vec<PageInfo>,
    width: f32,
    height: f32,
    unreadable_objects: usize,
    fingerprint: String,
}

impl SourcePdf {
    pub fn load(path: &Path, password: Option<&str>) -> Result<Self, LoadError> {
        let bytes = std::fs::read(path).map_err(|e| LoadError::Other(e.to_string()))?;
        Self::from_bytes(bytes, password)
    }

    pub fn from_bytes(bytes: Vec<u8>, password: Option<&str>) -> Result<Self, LoadError> {
        let fingerprint = Sha256::digest(&bytes)[..16].iter().map(|b| format!("{b:02x}")).collect();
        let options = password.map_or_else(LoadOptions::default, LoadOptions::with_password);
        let mut doc = Document::load_mem_with_options(&bytes, options)?;
        if doc.trailer.has(b"Encrypt") {
            return Err(LoadError::Password);
        }
        check_permissions(&doc, password.unwrap_or(""))?;
        let unreadable_objects = recover_objects(&mut doc, &bytes);
        let decrypted = doc.was_encrypted();
        doc.encryption_state = None;

        let pages = flatten_page_tree(&mut doc)?;
        if pages.is_empty() {
            return Err(LoadError::Other("The PDF has no pages.".into()));
        }

        // Render the original bytes where possible. The renderer honours crop boxes and user
        // units though, whereas crop areas refer to the media box.
        let needs_copy = decrypted
            || pages.iter().any(|page| {
                let dict = doc.get_dictionary(page.id);
                dict.is_ok_and(|d| d.has(b"CropBox") || d.has(b"UserUnit"))
            });
        let original = if needs_copy { None } else { Pdf::new(bytes).ok() };
        let pdf = match original {
            Some(pdf) if pdf.pages().len() == pages.len() => pdf,
            _ => render_copy(&doc, &pages)?,
        };
        if pdf.pages().len() != pages.len() {
            return Err(LoadError::Other("The page tree is damaged.".into()));
        }

        let (width, height) = pages.iter().map(PageInfo::size).fold((0.0, 0.0), |a, b| {
            (f32::max(a.0, b.0), f32::max(a.1, b.1))
        });
        Ok(Self { doc, pdf, pages, width, height, unreadable_objects, fingerprint })
    }

    pub fn page_count(&self) -> usize {
        self.pages.len()
    }

    /// Identifies the contents of the file.
    pub fn fingerprint(&self) -> &str {
        &self.fingerprint
    }

    /// The number of objects that are in use but damaged, and hence missing in cropped copies.
    pub fn unreadable_objects(&self) -> usize {
        self.unreadable_objects
    }

    /// The size of the largest page.
    pub fn size(&self) -> (f32, f32) {
        (self.width, self.height)
    }

    /// The size of the coordinate system of crop areas.
    pub fn view_size(&self) -> (i32, i32) {
        (self.width.round().max(1.0) as i32, self.height.round().max(1.0) as i32)
    }

    pub fn renderer(&self) -> &Pdf {
        &self.pdf
    }

    /// Converts a crop area to the user space of a page.
    fn crop_bounds(&self, page: PageInfo, area: Area) -> Bounds {
        let (view_width, view_height) = self.view_size();
        let sx = self.width / view_width as f32;
        let sy = self.height / view_height as f32;
        let (ax, ay) = page.to_user_space(
            area.x as f32 * sx,
            (view_height - area.bottom()) as f32 * sy,
        );
        let (bx, by) = page.to_user_space(
            area.right() as f32 * sx,
            (view_height - area.y) as f32 * sy,
        );
        Bounds { x0: ax.min(bx), y0: ay.min(by), x1: ax.max(bx), y1: ay.max(by) }
    }

    /// Creates a PDF of the given pages, which are zero-based and ascending. A page appears once
    /// for each of its crop areas, or once and in full if it has none.
    pub fn crop(&self, pages: &[(usize, Vec<Area>)]) -> Result<Vec<u8>, String> {
        let mut doc = self.doc.clone();
        let mut kids: Vec<Object> = Vec::new();

        for (index, areas) in pages {
            let page = self.pages[*index];
            let original = doc.get_dictionary(page.id).map_err(|e| describe(&e))?.clone();
            if areas.is_empty() {
                kids.push(page.id.into());
            }
            for (i, area) in areas.iter().enumerate() {
                let mut dict = if i == 0 { original.clone() } else { duplicate_page(&mut doc, &original) };
                let bounds = self.crop_bounds(page, *area).to_object();
                for key in ["MediaBox", "CropBox", "TrimBox", "BleedBox"] {
                    dict.set(key, bounds.clone());
                }
                dict.remove(b"ArtBox");
                let id = if i == 0 {
                    doc.set_object(page.id, dict);
                    page.id
                } else {
                    let id = doc.add_object(dict);
                    set_annotation_page(&mut doc, id);
                    id
                };
                kids.push(id.into());
            }
        }

        if pages.len() < self.pages.len() {
            let kept: HashSet<usize> = pages.iter().map(|(index, _)| *index).collect();
            self.remove_other_pages(&mut doc, &kept);
        }
        if kids.len() != self.pages.len() {
            // Labels are assigned by position, which has changed.
            doc.catalog_mut().map_err(|e| describe(&e))?.remove(b"PageLabels");
        }
        set_page_tree(&mut doc, kids).map_err(|e| describe(&e))?;
        add_keyword(&mut doc);
        doc.prune_objects();
        write(&mut doc).map_err(|e| e.to_string())
    }

    /// Removes everything but the kept pages, including what refers to the removed ones and might
    /// disclose their contents.
    fn remove_other_pages(&self, doc: &mut Document, kept: &HashSet<usize>) {
        let annotations = |index: usize| annotation_ids(doc, self.pages[index].id);
        let kept_annotations: HashSet<_> = kept.iter().copied().flat_map(annotations).collect();
        let removed: Vec<ObjectId> = (0..self.pages.len())
            .filter(|index| !kept.contains(index))
            .flat_map(|index| {
                let mut ids = annotations(index);
                ids.retain(|id| !kept_annotations.contains(id));
                ids.push(self.pages[index].id);
                ids
            })
            .collect();
        // References to missing objects are equivalent to null.
        for id in removed {
            doc.objects.remove(&id);
        }
        if let Ok(catalog) = doc.catalog_mut() {
            for key in [
                &b"Outlines"[..], b"Names", b"Dests", b"OpenAction", b"AA", b"Threads",
                b"PageLabels", b"StructTreeRoot", b"MarkInfo", b"AcroForm", b"PieceInfo",
                b"SpiderInfo", b"Collection", b"AF", b"Perms", b"DSS",
            ] {
                catalog.remove(key);
            }
        }
        for index in kept {
            if let Ok(page) = doc.get_dictionary_mut(self.pages[*index].id) {
                page.remove(b"StructParents");
                page.remove(b"B");
            }
        }
    }
}

/// Refuses to go on if a document that may not be changed was opened without its owner password.
fn check_permissions(doc: &Document, password: &str) -> Result<(), LoadError> {
    let Some(state) = &doc.encryption_state else { return Ok(()) };
    if state.permissions().intersects(Permissions::MODIFIABLE | Permissions::ASSEMBLABLE) {
        return Ok(());
    }
    // The encryption dictionary is gone after decryption, so restore it to check the password.
    let mut probe = Document::new();
    probe.trailer = doc.trailer.clone();
    let encrypt = state.encode().map_err(|e| LoadError::Other(e.to_string()))?;
    let id = probe.add_object(encrypt);
    probe.trailer.set("Encrypt", id);
    probe.authenticate_owner_password(password).map_err(|_| LoadError::OwnerPassword)
}

/// Replaces the page tree by a single node and gives every page its own object and all of the
/// attributes it used to inherit.
fn flatten_page_tree(doc: &mut Document) -> Result<Vec<PageInfo>, LoadError> {
    let root = doc.catalog()?.get(b"Pages")?.clone();
    let mut found = Vec::new();
    let mut visited = HashSet::new();
    // Nodes yet to be visited, last one first, along with what they inherit.
    let mut stack = vec![(root, Dictionary::new())];
    while let Some((node, mut inherited)) = stack.pop() {
        let Ok((id, object)) = doc.dereference(&node) else { continue };
        let Ok(dict) = object.as_dict() else { continue };
        if let Ok(kids) = dict.get_deref(b"Kids", doc).and_then(Object::as_array) {
            if id.is_some_and(|id| !visited.insert(id)) {
                continue;
            }
            for key in INHERITABLE {
                if let Ok(value) = dict.get(key) {
                    inherited.set(key, value.clone());
                }
            }
            stack.extend(kids.iter().rev().map(|kid| (kid.clone(), inherited.clone())));
        } else {
            for (key, value) in dict {
                inherited.set(key.clone(), value.clone());
            }
            found.push((id, inherited));
        }
    }

    let mut used = HashSet::new();
    let mut pages = Vec::with_capacity(found.len());
    for (id, mut dict) in found {
        let bounds = |key| dict.get(key).ok().and_then(|o| Bounds::from_object(o, doc));
        let media_box = bounds(b"MediaBox").unwrap_or(A4);
        let rotation = dict.get_deref(b"Rotate", doc).and_then(Object::as_i64).unwrap_or(0);
        let rotation = if rotation % 90 == 0 { rotation.rem_euclid(360) } else { 0 };
        dict.set("Type", "Page");
        dict.set("MediaBox", media_box.to_object());
        let id = match id {
            Some(id) if used.insert(id) => {
                doc.set_object(id, dict);
                id
            }
            // The same page occurs more than once, or it is no object of its own.
            _ => {
                let copy = duplicate_page(doc, &dict);
                doc.add_object(copy)
            }
        };
        pages.push(PageInfo { id, media_box, rotation });
    }
    set_page_tree(doc, pages.iter().map(|page| page.id.into()).collect())?;
    Ok(pages)
}

fn set_page_tree(doc: &mut Document, kids: Vec<Object>) -> lopdf::Result<()> {
    let count = kids.len() as i64;
    let ids: Vec<ObjectId> = kids.iter().filter_map(|kid| kid.as_reference().ok()).collect();
    let root = doc.add_object(dictionary! { "Type" => "Pages", "Count" => count, "Kids" => kids });
    for id in ids {
        doc.get_dictionary_mut(id)?.set("Parent", root);
    }
    doc.catalog_mut()?.set("Pages", root);
    Ok(())
}

fn annotation_ids(doc: &Document, page: ObjectId) -> Vec<ObjectId> {
    doc.get_dictionary(page)
        .and_then(|page| page.get_deref(b"Annots", doc))
        .and_then(Object::as_array)
        .map(|annots| annots.iter().filter_map(|a| a.as_reference().ok()).collect())
        .unwrap_or_default()
}

/// Copies a page such that it can stand next to the original: annotations must not be shared, and
/// the logical structure can refer to one of the pages only.
fn duplicate_page(doc: &mut Document, page: &Dictionary) -> Dictionary {
    let mut copy = page.clone();
    copy.remove(b"StructParents");
    copy.remove(b"B");
    let annotations: Vec<Dictionary> = page
        .get_deref(b"Annots", doc)
        .and_then(Object::as_array)
        .map(|annots| {
            annots
                .iter()
                .filter_map(|a| doc.dereference(a).ok()?.1.as_dict().ok().cloned())
                .collect()
        })
        .unwrap_or_default();
    let mut ids: Vec<Object> = Vec::new();
    for mut annotation in annotations {
        // Popups belong to the annotation they were created for.
        if annotation.get(b"Subtype").and_then(Object::as_name).is_ok_and(|s| s == b"Popup") {
            continue;
        }
        annotation.remove(b"Popup");
        annotation.remove(b"StructParent");
        ids.push(doc.add_object(annotation).into());
    }
    if ids.is_empty() {
        copy.remove(b"Annots");
    } else {
        copy.set("Annots", ids);
    }
    copy
}

fn set_annotation_page(doc: &mut Document, page: ObjectId) {
    for id in annotation_ids(doc, page) {
        if let Ok(annotation) = doc.get_dictionary_mut(id) {
            annotation.set("P", page);
        }
    }
}

/// A copy of the document whose pages are rendered up to the media box, at one unit per point.
fn render_copy(doc: &Document, pages: &[PageInfo]) -> Result<Pdf, LoadError> {
    let mut doc = doc.clone();
    for page in pages {
        let dict = doc.get_dictionary_mut(page.id)?;
        dict.remove(b"CropBox");
        dict.remove(b"UserUnit");
    }
    let bytes = write(&mut doc).map_err(|e| LoadError::Other(e.to_string()))?;
    Pdf::new(bytes).map_err(|e| LoadError::Other(e.to_string()))
}

fn add_keyword(doc: &mut Document) {
    let info = match doc.trailer.get(b"Info") {
        Ok(Object::Reference(id)) => doc.get_dictionary(*id).ok().cloned(),
        Ok(Object::Dictionary(dict)) => Some(dict.clone()),
        _ => None,
    };
    let mut info = info.unwrap_or_default();
    let mut keywords = info
        .get_deref(b"Keywords", doc)
        .and_then(lopdf::decode_text_string)
        .unwrap_or_default();
    if keywords.contains(KEYWORD) {
        return;
    }
    if !keywords.is_empty() && !keywords.ends_with(' ') {
        keywords.push(' ');
    }
    keywords.push_str(KEYWORD);
    info.set("Keywords", lopdf::text_string(&keywords));
    let id = doc.add_object(info);
    doc.trailer.set("Info", id);
}

fn write(doc: &mut Document) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    // Object streams keep files compact that used them before.
    if matches!(doc.reference_table.cross_reference_type, XrefType::CrossReferenceStream) {
        doc.save_modern(&mut bytes)?;
    } else {
        doc.save_to(&mut bytes)?;
    }
    Ok(bytes)
}

/// Writes a file such that an existing one is replaced only once the new one is complete.
pub fn write_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    // Replace the target of a symbolic link, not the link.
    let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let mut name = std::ffi::OsString::from(".");
    name.push(path.file_name().ok_or(io::ErrorKind::InvalidFilename)?);
    name.push(format!(".{}.tmp", std::process::id()));
    let temporary = path.with_file_name(name);
    let result = std::fs::write(&temporary, bytes).and_then(|()| {
        if let Ok(metadata) = std::fs::metadata(&path) {
            std::fs::set_permissions(&temporary, metadata.permissions())?;
        }
        std::fs::rename(&temporary, &path)
    });
    if result.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
    result
}
