use super::*;
use std::io::Write;

fn zipped(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for (name, data) in entries {
        out.start_file(*name, options).unwrap();
        out.write_all(data).unwrap();
    }
    out.finish().unwrap().into_inner()
}

fn docx(body: &str) -> Vec<u8> {
    let types = format!("<Types><Override ContentType=\"{DOCX_TYPE}\"/></Types>");
    zipped(&[
        ("[Content_Types].xml", types.as_bytes()),
        ("word/document.xml", body.as_bytes()),
    ])
}

#[test]
fn docx_headings_and_paragraphs() {
    let body = r#"<w:document xmlns:w="w"><w:body><w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Terms</w:t></w:r></w:p><w:p><w:r><w:t>Pay in 30 days &amp; keep</w:t></w:r></w:p></w:body></w:document>"#;
    assert_eq!(
        extract(Kind::Docx, &docx(body)).unwrap(),
        "# Terms\nPay in 30 days & keep\n"
    );
}

#[test]
fn xml_entity_expansion_is_not_done() {
    let body = r#"<!DOCTYPE d [<!ENTITY x "EXPANDED">]><w:document xmlns:w="w"><w:p><w:r><w:t>a&x;b</w:t></w:r></w:p></w:document>"#;
    let text = extract(Kind::Docx, &docx(body)).unwrap();
    assert!(!text.contains("EXPANDED"), "{text}");
}

#[test]
fn a_zip_that_is_not_a_word_file_is_damaged() {
    let renamed = zipped(&[
        ("word/document.xml", b"<p>x</p>"),
        ("[Content_Types].xml", b"<Types/>"),
    ]);
    assert_eq!(extract(Kind::Docx, &renamed), Err(Failure::Damaged));
    assert_eq!(
        extract(Kind::Docx, b"MZ\x90\x00 not a zip"),
        Err(Failure::Damaged)
    );
}

#[test]
fn zip_bomb_is_refused_by_unpacked_limit() {
    let zeros = vec![0u8; (MAX_UNPACKED + 1) as usize];
    let bomb = docx_with_extra(&zeros);
    assert_eq!(extract(Kind::Docx, &bomb), Err(Failure::TooLarge));
}

fn docx_with_extra(extra: &[u8]) -> Vec<u8> {
    let types = format!("<Types><Override ContentType=\"{DOCX_TYPE}\"/></Types>");
    zipped(&[
        ("[Content_Types].xml", types.as_bytes()),
        ("word/document.xml", b"<p>x</p>"),
        ("pad.bin", extra),
    ])
}

#[test]
fn output_is_cut_at_limit() {
    let long = "<w:p><w:r><w:t>".to_owned() + &"y".repeat(MAX_OUTPUT + 10) + "</w:t></w:r></w:p>";
    let text = extract(Kind::Docx, &docx(&long)).unwrap();
    assert!(text.len() <= MAX_OUTPUT && text.ends_with("[truncated]"));
}

#[test]
fn empty_document_says_no_text() {
    assert_eq!(
        extract(Kind::Docx, &docx("<w:document/>")),
        Err(Failure::NoText)
    );
}

/// A one-page PDF whose content stream is `content`, Flate-compressed.
fn pdf_with(content: &[u8]) -> Vec<u8> {
    pdf_dict(content, "/Filter /FlateDecode")
}

/// `pdf_with`, with `dict` (the filter and any other entries) in the content stream's dictionary.
fn pdf_dict(content: &[u8], dict: &str) -> Vec<u8> {
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    encoder.write_all(content).unwrap();
    let stream = encoder.finish().unwrap();
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    let objects: Vec<Vec<u8>> = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".to_vec(),
        [format!("<< /Length {} {dict} >>\nstream\n", stream.len()).into_bytes(), stream, b"\nendstream".to_vec()].concat(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
    ];
    for (index, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", index + 1).as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    }
    let xref = out.len();
    out.extend_from_slice(
        format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
    );
    for offset in offsets {
        out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        )
        .as_bytes(),
    );
    out
}

#[test]
fn pdf_pages_are_marked() {
    let text = extract(
        Kind::Pdf,
        &pdf_with(b"BT /F1 12 Tf 10 100 Td (Invoice 42) Tj ET"),
    )
    .unwrap();
    assert!(
        text.starts_with("[page 1]\n") && text.contains("Invoice 42"),
        "{text}"
    );
}

/// #626: text drawn with the quote operators, one line each.
#[test]
fn pdf_quote_operators_are_text() {
    let text = extract(
        Kind::Pdf,
        &pdf_with(b"BT /F1 12 Tf 14 TL 10 100 Td (First line) ' 1 2 (Second line) \" ET"),
    )
    .unwrap();
    let lines: Vec<&str> = text.lines().filter(|line| !line.is_empty()).collect();
    assert_eq!(lines, ["[page 1]", "First line", "Second line"], "{text}");
}

/// Rewriting a page for its quote operators keeps the text after an inline image.
#[test]
fn pdf_text_after_an_inline_image_is_kept() {
    let page = b"BT /F1 12 Tf (Before) ' ET BI /W 2 /H 1 /BPC 8 /CS /Gray ID \xff\xfe EI BT /F1 12 Tf (After) Tj ET";
    let text = extract(Kind::Pdf, &pdf_with(page)).unwrap();
    let lines: Vec<&str> = text.lines().filter(|line| !line.is_empty()).collect();
    assert_eq!(lines, ["[page 1]", "Before", "After"], "{text}");
}

#[test]
fn scan_without_text_says_so() {
    assert_eq!(
        extract(Kind::Pdf, &pdf_with(b"q 200 0 0 200 0 0 cm Q")),
        Err(Failure::NoText)
    );
}

#[test]
fn pdf_flate_bomb_is_refused() {
    let zeros = vec![b' '; (MAX_STREAM + 1) as usize];
    assert_eq!(
        extract(Kind::Pdf, &pdf_with(&zeros)),
        Err(Failure::TooLarge)
    );
}

#[test]
fn not_a_pdf_is_damaged() {
    assert_eq!(extract(Kind::Pdf, b"<html>"), Err(Failure::Damaged));
}

#[test]
fn sheet_with_wrong_package_is_damaged() {
    let fake = zipped(&[("[Content_Types].xml", b"<Types/>")]);
    assert_eq!(extract(Kind::Sheet, &fake), Err(Failure::Damaged));
}

#[test]
fn a_filter_array_counts_and_pictures_do_not() {
    let zeros = vec![b' '; (MAX_STREAM + 1) as usize];
    assert_eq!(
        extract(Kind::Pdf, &pdf_dict(&zeros, "/Filter [/FlateDecode]")),
        Err(Failure::TooLarge)
    );
    assert_ne!(
        extract(
            Kind::Pdf,
            &pdf_dict(&zeros, "/Subtype /Image /Filter /FlateDecode")
        ),
        Err(Failure::TooLarge)
    );
}

#[test]
fn password_protected_office_files_say_so() {
    let ole = [OLE.as_slice(), &[0u8; 504]].concat();
    assert_eq!(extract(Kind::Docx, &ole), Err(Failure::Encrypted));
    assert_eq!(extract(Kind::Xlsx, &ole), Err(Failure::Encrypted));
    // An .xls is an OLE file too and still goes to the spreadsheet reader.
    assert_ne!(extract(Kind::Sheet, &ole), Err(Failure::Encrypted));
}
