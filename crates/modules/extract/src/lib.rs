//! Text from attached PDF, Word, Excel and OpenDocument files (docs/attachment-extraction.md).
//! Runs only inside the sandboxed child `webagent-v3 --extract`: its parent, the app, applies the
//! limits and the sandbox before the first byte is read, reads at most `MAX_OUTPUT + 1`
//! bytes back and chooses the line the agent sees from the exit code alone. Every limit
//! here is counted while decompressing, never taken from a header.
pub mod child;
pub mod isolated;

use std::io::{Cursor, Read};

/// What the worker may ask for; it names the kind from the stored media type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Pdf,
    Docx,
    Odt,
    Sheet,
    /// An .xlsx upload: a sheet that may not be an older binary workbook.
    Xlsx,
}

impl Kind {
    pub fn from_arg(arg: &str) -> Option<Self> {
        Some(match arg {
            "pdf" => Self::Pdf,
            "docx" => Self::Docx,
            "odt" => Self::Odt,
            "sheet" => Self::Sheet,
            "xlsx" => Self::Xlsx,
            _ => return None,
        })
    }
}

/// Why no text came out. The exit code is the only thing the worker trusts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    Damaged = 10,
    Encrypted = 11,
    NoText = 12,
    TooLarge = 13,
    /// Two readers were already running and none finished within `isolated::QUEUE_WAIT`.
    Busy = 14,
}

pub const MAX_OUTPUT: usize = 2 * 1024 * 1024;
const MAX_UNPACKED: u64 = 100 * 1024 * 1024;
const MAX_ENTRIES: usize = 2000;
const MAX_PAGES: usize = 1000;
const MAX_CELLS: usize = 200_000;
const MAX_STREAM: u64 = 32 * 1024 * 1024;
const TRUNCATED: &str = "\n[truncated]";

/// Extract text, cut at `MAX_OUTPUT` with a "[truncated]" line.
pub fn extract(kind: Kind, bytes: &[u8]) -> Result<String, Failure> {
    let mut text = match kind {
        Kind::Pdf => pdf(bytes)?,
        Kind::Docx => office_text(bytes, "word/document.xml", Some(DOCX_TYPE))?,
        Kind::Odt => office_text(bytes, "content.xml", None)?,
        Kind::Sheet => sheet(bytes)?,
        // Office wraps a password-protected .xlsx in an OLE container.
        Kind::Xlsx if bytes.starts_with(&OLE) => return Err(Failure::Encrypted),
        Kind::Xlsx => sheet(bytes)?,
    };
    if text.trim().is_empty() {
        return Err(Failure::NoText);
    }
    if text.len() > MAX_OUTPUT {
        let mut cut = MAX_OUTPUT - TRUNCATED.len();
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        text.truncate(cut);
        text.push_str(TRUNCATED);
    }
    Ok(text)
}

const DOCX_TYPE: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml";

/// Read a whole stream, refusing once more than `cap` bytes come out.
fn read_capped(reader: impl Read, cap: u64) -> Result<Vec<u8>, Failure> {
    let mut out = Vec::new();
    reader
        .take(cap + 1)
        .read_to_end(&mut out)
        .map_err(|_| Failure::Damaged)?;
    if out.len() as u64 > cap {
        return Err(Failure::TooLarge);
    }
    Ok(out)
}

/// Open a zip and inflate every entry once, counting what really comes out. Returns the
/// entries asked for; everything else is only counted.
fn unzip(bytes: &[u8], wanted: &[&str]) -> Result<Vec<(String, Vec<u8>)>, Failure> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| Failure::Damaged)?;
    if archive.len() > MAX_ENTRIES {
        return Err(Failure::TooLarge);
    }
    let mut total = 0u64;
    let mut found = Vec::new();
    for index in 0..archive.len() {
        let entry = archive.by_index(index).map_err(|error| match error {
            zip::result::ZipError::UnsupportedArchive(_) => Failure::Encrypted,
            _ => Failure::Damaged,
        })?;
        if entry.encrypted() {
            return Err(Failure::Encrypted);
        }
        let name = entry.name().to_owned();
        let data = read_capped(entry, MAX_UNPACKED - total)?;
        total += data.len() as u64;
        if wanted.contains(&name.as_str()) {
            found.push((name, data));
        }
    }
    Ok(found)
}

fn entry<'a>(entries: &'a [(String, Vec<u8>)], name: &str) -> Option<&'a [u8]> {
    entries
        .iter()
        .find(|(n, _)| n == name)
        .map(|(_, d)| d.as_slice())
}

/// Word (`word/document.xml`) or OpenDocument text (`content.xml`). The package must say
/// what it is: `[Content_Types].xml` for Word, the `mimetype` entry for OpenDocument.
fn office_text(bytes: &[u8], body: &str, docx_type: Option<&str>) -> Result<String, Failure> {
    // Office wraps a password-protected .docx in an OLE container, not a zip.
    if docx_type.is_some() && bytes.starts_with(&OLE) {
        return Err(Failure::Encrypted);
    }
    let entries = unzip(bytes, &[body, "[Content_Types].xml", "mimetype"])?;
    let typed = match docx_type {
        Some(kind) => entry(&entries, "[Content_Types].xml")
            .is_some_and(|types| std::str::from_utf8(types).is_ok_and(|t| t.contains(kind))),
        None => {
            entry(&entries, "mimetype")
                == Some(b"application/vnd.oasis.opendocument.text".as_slice())
        }
    };
    if !typed {
        return Err(Failure::Damaged);
    }
    let xml = entry(&entries, body).ok_or(Failure::Damaged)?;
    xml_text(xml, docx_type.is_some())
}

/// Paragraph text from document XML. Only the five predefined entities and character
/// references are resolved; DTDs and custom entities are never expanded.
fn xml_text(xml: &[u8], word: bool) -> Result<String, Failure> {
    use quick_xml::events::Event;
    let mut reader = quick_xml::Reader::from_reader(xml);
    let mut buf = Vec::new();
    let mut out = String::new();
    loop {
        let event = reader
            .read_event_into(&mut buf)
            .map_err(|_| Failure::Damaged)?;
        match event {
            Event::Eof => break,
            Event::Start(ref e) | Event::Empty(ref e) => {
                let name = e.local_name();
                let name = name.as_ref();
                if word && name == b"pStyle" {
                    let heading = e
                        .attributes()
                        .flatten()
                        .any(|a| a.value.starts_with(b"Heading") || a.value.starts_with(b"Title"));
                    if heading && !out.ends_with("# ") {
                        out.push_str("# ");
                    }
                } else if (!word && name == b"h") && matches!(event, Event::Start(_)) {
                    out.push_str("# ");
                } else if name == b"tab" {
                    out.push('\t');
                } else if name == b"br" || name == b"line-break" {
                    out.push('\n');
                }
            }
            Event::End(ref e) => {
                let name = e.local_name();
                if matches!(name.as_ref(), b"p" | b"h") {
                    out.push('\n');
                }
            }
            Event::Text(t) => out.push_str(&t.decode().map_err(|_| Failure::Damaged)?),
            Event::CData(t) => out.push_str(&String::from_utf8_lossy(&t)),
            Event::GeneralRef(r) => {
                let name = r.decode().map_err(|_| Failure::Damaged)?;
                match name.as_ref() {
                    "amp" => out.push('&'),
                    "lt" => out.push('<'),
                    "gt" => out.push('>'),
                    "quot" => out.push('"'),
                    "apos" => out.push('\''),
                    // A numeric character reference; any other named entity is dropped, never expanded.
                    _ => {
                        if let Ok(Some(c)) = r.resolve_char_ref() {
                            out.push(c);
                        }
                    }
                }
            }
            _ => {}
        }
        if out.len() > MAX_OUTPUT * 2 {
            break;
        }
        buf.clear();
    }
    Ok(out)
}

/// The OLE compound-file signature: older binary Office files and encrypted Office packages.
const OLE: [u8; 8] = [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];

/// Spreadsheets: `[sheet Name]` then tab-separated rows, at most `MAX_CELLS` cells.
/// Zip-based sheets are unpacked once with the counting reader before calamine opens them.
fn sheet(bytes: &[u8]) -> Result<String, Failure> {
    use calamine::Reader as _;
    if bytes.starts_with(b"PK\x03\x04") {
        let entries = unzip(bytes, &["[Content_Types].xml", "mimetype"])?;
        let xlsx = entry(&entries, "[Content_Types].xml").is_some_and(|t| {
            std::str::from_utf8(t).is_ok_and(|t| t.contains("spreadsheetml.sheet.main+xml"))
        });
        let ods = entry(&entries, "mimetype")
            == Some(b"application/vnd.oasis.opendocument.spreadsheet".as_slice());
        if !xlsx && !ods {
            return Err(Failure::Damaged);
        }
    } else if !bytes.starts_with(&OLE) {
        return Err(Failure::Damaged);
    }
    let mut book = calamine::open_workbook_auto_from_rs(Cursor::new(bytes)).map_err(|error| {
        if error.to_string().to_ascii_lowercase().contains("password") {
            Failure::Encrypted
        } else {
            Failure::Damaged
        }
    })?;
    let mut out = String::new();
    let mut cells = 0usize;
    for name in book.sheet_names() {
        let range = book.worksheet_range(&name).map_err(|_| Failure::Damaged)?;
        out.push_str("[sheet ");
        out.push_str(&name);
        out.push_str("]\n");
        for row in range.rows() {
            cells += row.len();
            if cells > MAX_CELLS {
                out.push_str(TRUNCATED);
                return Ok(out);
            }
            let line: Vec<String> = row
                .iter()
                .map(|cell| cell.to_string().replace(['\t', '\n', '\r'], " "))
                .collect();
            out.push_str(line.join("\t").trim_end());
            out.push('\n');
        }
    }
    Ok(out)
}

/// For a page with `'` or `"` operators (next line, then show text; the text is the last operand),
/// put a content stream in its place that holds only what lopdf's text reader uses (`Tf`, `Tj`,
/// `TJ`, `ET`), each quote as a new text block with `Tj`: `ET` ends a line. Everything else is
/// left out, because an inline image does not survive being written again.
fn plain_text_operators(document: &mut lopdf::Document, page: lopdf::ObjectId) {
    use lopdf::content::Operation;
    let quote = |operation: &Operation| matches!(operation.operator.as_str(), "'" | "\"");
    let Ok(mut content) = document.get_and_decode_page_content(page) else {
        return;
    };
    if !content.operations.iter().any(quote) {
        return;
    }
    content.operations = content
        .operations
        .into_iter()
        .flat_map(|mut operation| match operation.operator.as_str() {
            "'" | "\"" => {
                let text = operation.operands.pop().into_iter().collect();
                vec![Operation::new("ET", vec![]), Operation::new("Tj", text)]
            }
            "Tf" | "Tj" | "TJ" | "ET" => vec![operation],
            _ => vec![],
        })
        .collect();
    // A page that cannot be rewritten is read as it is.
    let Ok(bytes) = content.encode() else {
        return;
    };
    let text = document.add_object(lopdf::Stream::new(lopdf::Dictionary::new(), bytes));
    if let Ok(page) = document.get_dictionary_mut(page) {
        page.set("Contents", text);
    }
}

/// PDF text with `[page N]` markers. Every Flate stream of a page is inflated once with a
/// per-stream and a total cap before lopdf decodes it; the child's memory limit is the
/// backstop for anything else.
fn pdf(bytes: &[u8]) -> Result<String, Failure> {
    if !bytes.starts_with(b"%PDF-") {
        return Err(Failure::Damaged);
    }
    let mut document = lopdf::Document::load_mem(bytes).map_err(|error| match error {
        lopdf::Error::Decryption(_) | lopdf::Error::UnsupportedSecurityHandler(_) => {
            Failure::Encrypted
        }
        _ => Failure::Damaged,
    })?;
    if document.is_encrypted() {
        return Err(Failure::Encrypted);
    }
    let mut total = 0u64;
    for object in document.objects.values() {
        if let lopdf::Object::Stream(stream) = object {
            // Pictures are never read for text, so they do not count towards the limits.
            let picture = stream
                .dict
                .get(b"Subtype")
                .ok()
                .and_then(|s| s.as_name().ok())
                == Some(b"Image".as_slice());
            // The filter may be one name or an array of them.
            let flate = match stream.dict.get(b"Filter") {
                Ok(lopdf::Object::Name(name)) => name == b"FlateDecode",
                Ok(lopdf::Object::Array(filters)) => filters
                    .iter()
                    .any(|f| f.as_name().ok() == Some(b"FlateDecode".as_slice())),
                _ => false,
            };
            if flate && !picture {
                let inflated = read_capped(
                    flate2::read::ZlibDecoder::new(stream.content.as_slice()),
                    MAX_STREAM.min(MAX_UNPACKED - total),
                )
                .or_else(|failure| {
                    if failure == Failure::Damaged {
                        Ok(Vec::new())
                    } else {
                        Err(failure)
                    }
                })?;
                total += inflated.len() as u64;
            }
        }
    }
    let pages = document.get_pages();
    if pages.len() > MAX_PAGES {
        return Err(Failure::TooLarge);
    }
    let mut out = String::new();
    for (number, page) in &pages {
        plain_text_operators(&mut document, *page);
        let text = document.extract_text(&[*number]).unwrap_or_default();
        out.push_str(&format!("[page {number}]\n"));
        out.push_str(text.trim_end());
        out.push('\n');
        if out.len() > MAX_OUTPUT {
            break;
        }
    }
    if out
        .lines()
        .all(|line| line.starts_with("[page ") || line.trim().is_empty())
    {
        return Err(Failure::NoText);
    }
    Ok(out)
}

#[cfg(test)]
mod tests;
