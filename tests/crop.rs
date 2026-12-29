mod common;

use common::{Page, a4, bytes, document, finish};
use hayro::RenderCache;
use lopdf::{
    Document, EncryptionState, EncryptionVersion, Object, Permissions, dictionary,
};
use pagetrim::geometry::Area;
use pagetrim::pdf::{LoadError, SourcePdf, write_file};
use pagetrim::render::{Image, render_page};

fn load(bytes: Vec<u8>) -> SourcePdf {
    SourcePdf::from_bytes(bytes, None).unwrap()
}

fn render(source: &SourcePdf, page: usize) -> Image {
    render_page(source, &RenderCache::new(), page, 1.0).unwrap()
}

fn assert_shows(cropped: &Image, original: &Image, area: Area) {
    assert_eq!(cropped.size(), (area.w as usize, area.h as usize));
    for y in 0..area.h as usize {
        for x in 0..area.w as usize {
            let expected = original.pixel(x + area.x as usize, y + area.y as usize);
            assert_eq!(cropped.pixel(x, y), expected, "at {x}, {y} of {area:?}");
        }
    }
}

/// The result shows exactly what was inside of the area, whatever the page is like.
#[test]
fn crops_what_was_selected() {
    for rotation in [0, 90, 180, 270, -90] {
        for media_box in [[0, 0, 600, 800], [-100, 50, 500, 450]] {
            let source = load(bytes(document(&[Page { media_box, rotation }])));
            let original = render(&source, 0);
            for area in [Area::new(20, 40, 200, 100), Area::new(300, 260, 100, 140)] {
                let result = load(source.crop(&[(0, vec![area])]).unwrap());
                assert_shows(&render(&result, 0), &original, area);
            }
        }
    }
}

#[test]
fn smaller_pages_are_aligned_at_the_lower_left() {
    let small = Page { media_box: [0, 0, 300, 200], rotation: 0 };
    let source = load(bytes(document(&[a4(), small])));
    assert_eq!(source.view_size(), (600, 800));
    let area = Area::new(100, 650, 150, 100);
    let result = load(source.crop(&[(0, vec![]), (1, vec![area])]).unwrap());
    let doc = Document::load_mem(&source.crop(&[(0, vec![]), (1, vec![area])]).unwrap()).unwrap();
    let page = doc.get_dictionary(doc.get_pages()[&2]).unwrap();
    let media_box: Vec<_> = page.get(b"MediaBox").unwrap().as_array().unwrap().iter()
        .map(|v| v.as_float().unwrap()).collect();
    assert_eq!(media_box, [100.0, 50.0, 250.0, 150.0]);
    assert_eq!(result.page_count(), 2);
}

#[test]
fn one_page_per_area_in_order() {
    let source = load(bytes(document(&[a4(), a4(), a4()])));
    let (a, b) = (Area::new(300, 0, 300, 800), Area::new(0, 0, 300, 400));
    let bytes = source.crop(&[(0, vec![a, b]), (1, vec![]), (2, vec![b])]).unwrap();
    let result = load(bytes.clone());
    assert_eq!(result.page_count(), 4);

    let doc = Document::load_mem(&bytes).unwrap();
    let pages: Vec<_> = doc.get_pages().into_values().collect();
    let boxes: Vec<_> = pages.iter().map(|id| {
        let page = doc.get_dictionary(*id).unwrap();
        let values = page.get(b"MediaBox").unwrap().as_array().unwrap();
        [0, 1, 2, 3].map(|i| values[i].as_float().unwrap())
    }).collect();
    assert_eq!(boxes, [
        [300.0, 0.0, 600.0, 800.0], [0.0, 400.0, 300.0, 800.0],
        [0.0, 0.0, 600.0, 800.0], [0.0, 400.0, 300.0, 800.0],
    ]);

    let first = doc.get_dictionary(pages[0]).unwrap();
    for key in [&b"CropBox"[..], b"TrimBox", b"BleedBox"] {
        assert_eq!(first.get(key).unwrap(), first.get(b"MediaBox").unwrap());
    }

    // Annotations belong to one page each, and refer to it.
    let mut seen = std::collections::HashSet::new();
    for id in &pages {
        for annotation in doc.get_dictionary(*id).unwrap().get(b"Annots").unwrap().as_array().unwrap() {
            let annotation = annotation.as_reference().unwrap();
            assert!(seen.insert(annotation));
            let page = doc.get_dictionary(annotation).unwrap().get(b"P").unwrap();
            assert_eq!(page.as_reference().unwrap(), *id);
        }
    }

    // The outline still leads to its page; labels would be off by one from now on.
    let catalog = doc.catalog().unwrap();
    assert!(!catalog.has(b"PageLabels"));
    let outline = doc.get_dictionary(catalog.get(b"Outlines").unwrap().as_reference().unwrap()).unwrap();
    let item = doc.get_dictionary(outline.get(b"First").unwrap().as_reference().unwrap()).unwrap();
    assert_eq!(item.get(b"Dest").unwrap().as_array().unwrap()[0].as_reference().unwrap(), pages[3]);
}

#[test]
fn keeps_the_document_information() {
    let source = load(bytes(document(&[a4()])));
    let once = source.crop(&[(0, vec![Area::new(0, 0, 100, 100)])]).unwrap();
    let twice = load(once).crop(&[(0, vec![])]).unwrap();
    let doc = Document::load_mem(&twice).unwrap();
    let info = doc.get_dictionary(doc.trailer.get(b"Info").unwrap().as_reference().unwrap()).unwrap();
    let text = |key| lopdf::decode_text_string(info.get(key).unwrap()).unwrap();
    assert_eq!(text(b"Title"), "Größe");
    assert_eq!(text(b"Keywords"), "übung Cropped with Pagetrim");
}

#[test]
fn a_single_page_carries_nothing_of_the_others() {
    let source = load(bytes(document(&[a4(), a4(), a4()])));
    let area = Area::new(20, 20, 100, 100);
    let bytes = source.crop(&[(1, vec![area])]).unwrap();
    let doc = Document::load_mem(&bytes).unwrap();
    assert_eq!(doc.get_pages().len(), 1);
    // Look at the objects, as the file itself is compressed.
    let contains = |text: &str| {
        let text = Object::string_literal(text);
        doc.objects.values().filter_map(|o| o.as_dict().ok())
            .any(|dict| dict.iter().any(|(_, value)| *value == text))
    };
    assert!(contains("note on page 2"));
    for other in ["note on page 1", "note on page 3", "last chapter"] {
        assert!(!contains(other), "{other}");
    }
    // Streams with a type are those that contain the objects.
    let is_content = |o: &&Object| o.as_stream().is_ok_and(|s| !s.dict.has(b"Type"));
    let streams = doc.objects.values().filter(is_content).count();
    assert_eq!(streams, 1);
    assert_shows(&render(&load(bytes), 0), &render(&source, 1), area);
}

/// Pages may inherit attributes, occur twice, and have a crop box that is to be ignored.
#[test]
fn unusual_page_trees() {
    let mut doc = document(&[a4()]);
    let page = doc.get_pages()[&1];
    let root = doc.catalog().unwrap().get(b"Pages").unwrap().as_reference().unwrap();
    let node = doc.new_object_id();
    let dict = doc.get_dictionary_mut(page).unwrap();
    dict.set("Parent", node);
    let media_box = dict.remove(b"MediaBox").unwrap();
    dict.remove(b"Rotate");
    dict.remove(b"Type");
    dict.set("CropBox", vec![10.into(), 10.into(), 50.into(), Object::from(50)]);
    dict.set("UserUnit", 2);
    let kids: Vec<Object> = vec![page.into(), page.into()];
    doc.set_object(node, dictionary! {
        "Type" => "Pages", "Parent" => root, "Kids" => kids, "Count" => 2, "MediaBox" => media_box,
        "Rotate" => 90,
    });
    finish(&mut doc, root, vec![node.into()]);

    let source = load(bytes(doc));
    assert_eq!(source.page_count(), 2);
    assert_eq!(source.view_size(), (800, 600));
    let area = Area::new(100, 200, 300, 100);
    let result = load(source.crop(&[(0, vec![]), (1, vec![area])]).unwrap());
    assert_eq!(result.page_count(), 2);
    assert_shows(&render(&source, 1), &render(&source, 0), Area::new(0, 0, 800, 600));
    let single = load(source.crop(&[(1, vec![area])]).unwrap());
    assert_shows(&render(&single, 0), &render(&source, 0), area);
}

fn encrypted(owner: &str, user: &str, permissions: Permissions) -> Vec<u8> {
    let mut doc = document(&[a4()]);
    let version = EncryptionVersion::V2 {
        document: &doc, owner_password: owner, user_password: user, key_length: 128, permissions,
    };
    let state = EncryptionState::try_from(version).unwrap();
    doc.encrypt(&state).unwrap();
    bytes(doc)
}

#[test]
fn passwords() {
    let load = |bytes: &[u8], password| SourcePdf::from_bytes(bytes.to_vec(), password);
    let file = encrypted("owner", "user", Permissions::all());
    assert!(matches!(load(&file, None), Err(LoadError::Password)));
    assert!(matches!(load(&file, Some("wrong")), Err(LoadError::Password)));
    for password in ["user", "owner"] {
        let source = load(&file, Some(password)).unwrap();
        let area = Area::new(0, 0, 100, 100);
        let result = load(&source.crop(&[(0, vec![area])]).unwrap(), None).unwrap();
        assert_shows(&render(&result, 0), &render(&source, 0), area);
    }

    // Readable by everyone, but not to be changed.
    let file = encrypted("owner", "", Permissions::PRINTABLE);
    assert!(matches!(load(&file, None), Err(LoadError::OwnerPassword)));
    assert!(matches!(load(&file, Some("wrong")), Err(LoadError::OwnerPassword)));
    assert!(load(&file, Some("owner")).is_ok());
    assert!(load(&encrypted("owner", "", Permissions::all()), None).is_ok());
}

#[test]
fn damaged_files_are_reported() {
    for bytes in [&b""[..], b"no PDF at all", b"%PDF-1.4\n%%EOF"] {
        assert!(matches!(SourcePdf::from_bytes(bytes.to_vec(), None), Err(LoadError::Other(_))));
    }
}

#[test]
fn files_are_replaced_as_a_whole() {
    let directory = std::env::temp_dir().join(format!("pagetrim-test-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let file = directory.join("out.pdf");
    write_file(&file, b"one").unwrap();
    write_file(&file, b"two").unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), b"two");
    assert_eq!(std::fs::read_dir(&directory).unwrap().count(), 1);
    assert!(write_file(&directory.join("missing").join("out.pdf"), b"").is_err());
    std::fs::remove_dir_all(&directory).unwrap();
}

/// Some programs write a space where a line break should be, or a wrong length.
#[test]
fn streams_that_need_repair() {
    let area = Area::new(20, 20, 300, 300);
    let intact = bytes(document(&[a4()]));
    let expected = render(&load(intact.clone()), 0);
    let replace = |bytes: &mut Vec<u8>, from: &[u8], to: &[u8]| {
        assert_eq!(from.len(), to.len());
        let position = bytes.windows(from.len()).position(|w| w == from).unwrap();
        bytes[position..position + to.len()].copy_from_slice(to);
    };

    let object_count = |bytes: &[u8]| Document::load_mem(bytes).unwrap().objects.len();
    let mut damaged = intact.clone();
    replace(&mut damaged, b"\nendstream", b" endstream");
    assert!(object_count(&damaged) < object_count(&intact), "no need for repair");
    for wrong_length in [false, true] {
        if wrong_length {
            let key = b"/Length ";
            let position = damaged.windows(key.len()).position(|w| w == key).unwrap() + key.len();
            damaged[position] = if damaged[position] == b'9' { b'8' } else { b'9' };
        }
        let source = load(damaged.clone());
        assert_eq!(source.unreadable_objects(), 0);
        let result = load(source.crop(&[(0, vec![area])]).unwrap());
        assert_shows(&render(&result, 0), &expected, area);
    }

    replace(&mut damaged, b"endstream", b"endstrxxx");
    let source = SourcePdf::from_bytes(damaged, None).unwrap();
    assert_eq!(source.unreadable_objects(), 1);
}
