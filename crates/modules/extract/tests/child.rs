//! The real reader under its real filter and limits: this test binary runs itself as the
//! child (`--extract KIND`, the same `child::run` main calls), so a system call missing from
//! the allowlist shows up here instead of as "damaged" for every file in production.
use std::io::{Cursor, Write};
use webagent_extract::{child, isolated, Failure};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("--extract") => std::process::exit(child::run(args.get(2).cloned())),
        // Confined like the reader, then try to open a file: the filter must kill it.
        Some("--try-open") => {
            if child::confine().is_err() {
                std::process::exit(2);
            }
            let opened = std::fs::File::open("/proc/self/status").is_ok();
            std::process::exit(if opened { 0 } else { 1 });
        }
        _ => {}
    }
    // A filtered run that names another test must not count this one.
    let name = "the_confined_child_reads_every_kind";
    let filters: Vec<String> = std::env::args()
        .skip(1)
        .filter(|arg| !arg.starts_with('-'))
        .collect();
    if !filters.is_empty() && !filters.iter().any(|filter| name.contains(filter.as_str())) {
        println!("\ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 1 filtered out\n");
        return;
    }
    let me = std::env::current_exe().unwrap();
    let read = |kind: &str, bytes: &[u8]| {
        isolated::run_program(&me, &["--extract", kind], bytes)
            .map(|out| String::from_utf8(out).unwrap())
    };
    let docx = read("docx", &docx()).unwrap();
    assert!(
        docx.contains("# Terms") && docx.contains("Pay in 30 days"),
        "{docx}"
    );
    let odt = read("odt", &odt()).unwrap();
    assert!(odt.contains("Opening hours"), "{odt}");
    let xlsx = read("xlsx", &xlsx()).unwrap();
    assert!(
        xlsx.contains("[sheet Prices]") && xlsx.contains("Tea\t3"),
        "{xlsx}"
    );
    let pdf = read("pdf", &pdf()).unwrap();
    assert!(
        pdf.starts_with("[page 1]") && pdf.contains("Invoice 42"),
        "{pdf}"
    );
    assert_eq!(read("pdf", b"not a pdf"), Err(Failure::Damaged));
    // An open() inside the confined child kills it with SIGSYS (the filter's kill action),
    // not any other failure. `--try-open` exists only in this test binary.
    let status = std::process::Command::new(&me)
        .arg("--try-open")
        .env_clear()
        .status()
        .unwrap();
    assert_eq!(
        std::os::unix::process::ExitStatusExt::signal(&status),
        Some(libc::SIGSYS),
        "{status:?}"
    );
    println!("child: real reader read docx, odt, xlsx and pdf; open() was killed");
    println!("test {name} ... ok");
    // The broker counts one such line per test program when it replays a finished build.
    println!("\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n");
}

fn zipped(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let stored =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    let deflated = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for (name, data) in entries {
        out.start_file(
            *name,
            if *name == "mimetype" {
                stored
            } else {
                deflated
            },
        )
        .unwrap();
        out.write_all(data).unwrap();
    }
    out.finish().unwrap().into_inner()
}

fn docx() -> Vec<u8> {
    zipped(&[
        ("[Content_Types].xml", br#"<Types><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#),
        ("word/document.xml", br#"<w:document xmlns:w="w"><w:body><w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Terms</w:t></w:r></w:p><w:p><w:r><w:t>Pay in 30 days</w:t></w:r></w:p></w:body></w:document>"#),
    ])
}

fn odt() -> Vec<u8> {
    zipped(&[
        ("mimetype", b"application/vnd.oasis.opendocument.text"),
        ("content.xml", br#"<office:document-content xmlns:office="o" xmlns:text="t"><office:body><office:text><text:h>Opening hours</text:h><text:p>9 to 5</text:p></office:text></office:body></office:document-content>"#),
    ])
}

fn xlsx() -> Vec<u8> {
    zipped(&[
        ("[Content_Types].xml", br#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/></Types>"#),
        ("_rels/.rels", br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#),
        ("xl/workbook.xml", br#"<?xml version="1.0" encoding="UTF-8"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Prices" sheetId="1" r:id="rId1"/></sheets></workbook>"#),
        ("xl/_rels/workbook.xml.rels", br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/></Relationships>"#),
        ("xl/worksheets/sheet1.xml", br#"<?xml version="1.0" encoding="UTF-8"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>Tea</t></is></c><c r="B1"><v>3</v></c></row></sheetData></worksheet>"#),
    ])
}

fn pdf() -> Vec<u8> {
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder
        .write_all(b"BT /F1 12 Tf 10 100 Td (Invoice 42) Tj ET")
        .unwrap();
    let stream = encoder.finish().unwrap();
    let objects: Vec<Vec<u8>> = vec![
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>".to_vec(),
        [format!("<< /Length {} /Filter /FlateDecode >>\nstream\n", stream.len()).into_bytes(), stream, b"\nendstream".to_vec()].concat(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
    ];
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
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
