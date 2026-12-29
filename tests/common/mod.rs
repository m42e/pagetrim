//! PDF files to test with.

use lopdf::{Dictionary, Document, Object, ObjectId, Stream, dictionary};

pub struct Page {
    pub media_box: [i64; 4],
    pub rotation: i64,
}

/// Content that looks different everywhere: a grid of rectangles in changing colours.
fn grid([x0, y0, x1, y1]: [i64; 4], seed: i64) -> Vec<u8> {
    let mut content = String::new();
    for y in (y0..y1).step_by(20) {
        for x in (x0..x1).step_by(20) {
            let part = |n: i64| (n.rem_euclid(5)) as f32 / 5.0;
            let (r, g, b) = (part((x - x0) / 20 + seed), part((y - y0) / 20), part((x + y) / 60));
            content += &format!("{r} {g} {b} rg {x} {y} 20 20 re f\n");
        }
    }
    content.into_bytes()
}

/// A document with the given pages, an outline, annotations and document information.
pub fn document(pages: &[Page]) -> Document {
    let mut doc = Document::with_version("1.4");
    let root = doc.new_object_id();
    let mut kids: Vec<Object> = Vec::new();
    for (i, page) in pages.iter().enumerate() {
        let content = doc.add_object(Stream::new(dictionary! {}, grid(page.media_box, i as i64)));
        let id = doc.new_object_id();
        let [x0, y0, ..] = page.media_box;
        let popup = doc.new_object_id();
        let note = doc.add_object(dictionary! {
            "Type" => "Annot", "Subtype" => "Text", "P" => id, "Popup" => popup, "F" => 2,
            "Contents" => Object::string_literal(format!("note on page {}", i + 1)),
            "Rect" => vec![x0.into(), y0.into(), (x0 + 10).into(), (y0 + 10).into()],
        });
        doc.set_object(popup, dictionary! {
            "Type" => "Annot", "Subtype" => "Popup", "P" => id, "Parent" => note,
            "Rect" => vec![x0.into(), y0.into(), (x0 + 10).into(), (y0 + 10).into()],
        });
        doc.set_object(id, dictionary! {
            "Type" => "Page", "Parent" => root, "Contents" => content, "StructParents" => i as i64,
            "MediaBox" => page.media_box.map(Object::from).to_vec(), "Rotate" => page.rotation,
            "ArtBox" => page.media_box.map(Object::from).to_vec(),
            "Resources" => Dictionary::new(),
            "Annots" => vec![note.into(), popup.into()],
        });
        kids.push(id.into());
    }
    finish(&mut doc, root, kids);
    doc
}

pub fn finish(doc: &mut Document, root: ObjectId, kids: Vec<Object>) {
    let last = kids.last().cloned().unwrap_or(Object::Null);
    let count = kids.len() as i64;
    doc.set_object(root, dictionary! { "Type" => "Pages", "Kids" => kids, "Count" => count });
    let outline = doc.new_object_id();
    let item = doc.add_object(dictionary! {
        "Title" => Object::string_literal("last chapter"), "Parent" => outline,
        "Dest" => vec![last, "Fit".into()],
    });
    doc.set_object(outline, dictionary! { "First" => item, "Last" => item, "Count" => 1 });
    let catalog = doc.add_object(dictionary! {
        "Type" => "Catalog", "Pages" => root, "Outlines" => outline,
        "PageLabels" => dictionary! { "Nums" => vec![0.into(), dictionary! { "S" => "r" }.into()] },
    });
    let info = doc.add_object(dictionary! {
        "Title" => lopdf::text_string("Größe"), "Keywords" => lopdf::text_string("übung"),
    });
    doc.trailer.set("Root", catalog);
    doc.trailer.set("Info", info);
    let id = Object::string_literal("0123456789abcdef");
    doc.trailer.set("ID", vec![id.clone(), id]);
}

pub fn bytes(mut doc: Document) -> Vec<u8> {
    let mut bytes = Vec::new();
    doc.save_to(&mut bytes).unwrap();
    bytes
}

pub fn a4() -> Page {
    Page { media_box: [0, 0, 600, 800], rotation: 0 }
}
