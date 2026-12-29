//! Recovers streams that lopdf leaves out without telling.
//!
//! Some old programs put a space instead of a line break before `endstream`, or got the length of
//! the stream wrong. Without this module, texts and fonts would go missing in the results.

use std::io::Write as _;

use lopdf::xref::XrefEntry;
use lopdf::{Dictionary, Document, Object, ObjectId, Stream};

/// Adds the missing objects to `doc` as far as possible, which was loaded from `bytes`. Returns
/// the number of objects that are in use but cannot be read.
pub fn recover_objects(doc: &mut Document, bytes: &[u8]) -> usize {
    // Offsets are relative to the header, which other data may precede.
    let bytes = &bytes[find(bytes, b"%PDF-").unwrap_or(0)..];
    let mut offsets: Vec<usize> = doc
        .reference_table
        .entries
        .values()
        .filter_map(|entry| match entry {
            XrefEntry::Normal { offset, .. } => Some(*offset as usize),
            _ => None,
        })
        .collect();
    offsets.sort_unstable();
    let source = |offset: usize| {
        let next = offsets.partition_point(|&next| next <= offset);
        let end = offsets.get(next).copied().unwrap_or(bytes.len()).min(bytes.len());
        bytes.get(offset..end).unwrap_or_default()
    };

    loop {
        let mut unreadable = 0;
        let mut recovered = Vec::new();
        for id in doc.traverse_objects(|_| {}) {
            if doc.objects.contains_key(&id) {
                continue;
            }
            match doc.reference_table.entries.get(&id.0) {
                Some(XrefEntry::Normal { offset, .. }) => {
                    let source = source(*offset as usize);
                    if is_empty(source) {
                        continue;
                    }
                    // What was encrypted would have to be decrypted, too.
                    let stream = if doc.was_encrypted() { None } else { parse_stream(id, source) };
                    match stream {
                        Some(stream) => recovered.push((id, stream)),
                        None => unreadable += 1,
                    }
                }
                Some(XrefEntry::Compressed { .. }) => unreadable += 1,
                // References to objects that do not exist are allowed.
                _ => {}
            }
        }
        if recovered.is_empty() {
            return unreadable;
        }
        // These may refer to further objects.
        for (id, stream) in recovered {
            doc.objects.insert(id, Object::Stream(stream));
        }
    }
}

/// The part of an object after its header, `1 0 obj`.
fn body(source: &[u8]) -> Option<&[u8]> {
    let start = find(source, b"obj")? + 3;
    // The header has nothing but digits and white space.
    let is_header = source[..start - 3].iter().all(|b| b.is_ascii_digit() || b.is_ascii_whitespace());
    is_header.then(|| &source[start..])
}

fn is_empty(source: &[u8]) -> bool {
    body(source).is_some_and(|body| body.trim_ascii_start().starts_with(b"endobj"))
}

fn parse_stream(id: ObjectId, source: &[u8]) -> Option<Stream> {
    let header = source.split(|b| b.is_ascii_whitespace()).find(|part| !part.is_empty())?;
    if header != id.0.to_string().as_bytes() {
        return None;
    }
    let body = body(source)?;
    let keyword = find(body, b"stream")?;
    let dict = parse_dictionary(&body[..keyword])?;
    let data = &body[keyword + b"stream".len()..];
    let data = data.strip_prefix(b"\r\n").or(data.strip_prefix(b"\n")).or(data.strip_prefix(b"\r"))?;
    let end = data.windows(9).rposition(|window| window == b"endstream")?;
    let data = &data[..end];

    let length = dict.get(b"Length").and_then(Object::as_i64).ok();
    let length = length.and_then(|length| usize::try_from(length).ok());
    let data = match length.and_then(|length| data.split_at_checked(length)) {
        Some((data, rest)) if rest.trim_ascii().is_empty() => data,
        // The length is wrong, so all that can be told is where the data ends.
        _ => data
            .strip_suffix(b"\r\n")
            .or(data.strip_suffix(b"\n"))
            .or(data.strip_suffix(b"\r"))
            .or(data.strip_suffix(b" "))
            .unwrap_or(data),
    };
    Some(Stream::new(dict, data.to_vec()))
}

/// Has lopdf parse a dictionary, for which it offers nothing but loading a whole document.
fn parse_dictionary(source: &[u8]) -> Option<Dictionary> {
    let mut file = b"%PDF-1.4\n".to_vec();
    let start = file.len();
    file.extend_from_slice(b"1 0 obj\n");
    file.extend_from_slice(source);
    file.extend_from_slice(b"\nendobj\n");
    let xref = file.len();
    write!(
        file,
        "xref\n0 2\n0000000000 65535 f \n{start:010} 00000 n \n\
         trailer\n<</Size 2/Root 1 0 R>>\nstartxref\n{xref}\n%%EOF\n"
    )
    .ok()?;
    let mut doc = Document::load_mem(&file).ok()?;
    match doc.objects.remove(&(1, 0))? {
        Object::Dictionary(dict) => Some(dict),
        _ => None,
    }
}

fn find(bytes: &[u8], pattern: &[u8]) -> Option<usize> {
    bytes.windows(pattern.len()).position(|window| window == pattern)
}

#[cfg(test)]
mod tests {
    use lopdf::dictionary;

    use super::*;

    #[test]
    fn streams_with_unusual_ends() {
        let parse = |source: &[u8]| parse_stream((7, 0), source).map(|stream| stream.content);
        let expected = Some(b"abc ".to_vec());
        assert_eq!(parse(b"7 0 obj<</Length 4>>stream\nabc  endstream\nendobj\n"), expected);
        assert_eq!(parse(b"7 0 obj <</Length 9>>\nstream\r\nabc \r\nendstream endobj"), expected);
        assert_eq!(parse(b"7 0 obj <</Length 1 0 R>> stream\nabc endstream\nendobj"), Some(b"abc".to_vec()));
        assert_eq!(parse(b"8 0 obj<</Length 4>>stream\nabc  endstream\nendobj\n"), None);
        assert_eq!(parse(b"7 0 obj<</Length 4>>"), None);
        assert_eq!(parse(b""), None);
    }

    #[test]
    fn dictionaries() {
        let expected = dictionary! { "Length" => 5, "Filter" => "FlateDecode" };
        assert_eq!(parse_dictionary(b"<</Length 5\n/Filter/FlateDecode>>"), Some(expected));
        assert_eq!(parse_dictionary(b"<</Length"), None);
    }
}
