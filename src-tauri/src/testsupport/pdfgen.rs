//! A tiny PDF writer for tests: one Helvetica text line per `Tj`, one content stream per page.

fn escape(line: &str) -> String {
    let mut out = String::new();
    for c in line.chars() {
        match c {
            '(' | ')' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            c if (c as u32) < 128 => out.push(c),
            _ => out.push('?'),
        }
    }
    out
}

/// Build a PDF whose page `i` shows `pages[i]` line by line, top to bottom.
pub fn build_pdf(pages: &[Vec<String>]) -> Vec<u8> {
    build(pages, false, false)
}

/// The same, with the pages in a Pages node under the root Pages node.
pub fn build_pdf_nested(pages: &[Vec<String>]) -> Vec<u8> {
    build(pages, false, true)
}

/// The same, written as `/Type/Page` with no space, as many PDF writers do.
pub fn build_pdf_compact(pages: &[Vec<String>]) -> Vec<u8> {
    build(pages, true, false)
}

/// The same with one more object, which no page uses. The PDF library parses it all the same.
pub fn build_pdf_with(pages: &[Vec<String>], extra_object: String) -> Vec<u8> {
    let mut objects = page_objects(pages, false, false);
    objects.push(extra_object);
    assemble(&objects, "")
}

/// The same, with the objects changed by `edit` before they are written.
pub fn build_pdf_edited(pages: &[Vec<String>], edit: impl FnOnce(&mut Vec<String>)) -> Vec<u8> {
    let mut objects = page_objects(pages, false, false);
    edit(&mut objects);
    assemble(&objects, "")
}

/// Lay something on top of a page, counted from 0, such as a form field.
pub fn put_on_top(objects: &mut [String], page: usize, entries: &str) {
    let with = format!(" /Annots [<< /Type /Annot {entries} /Rect [50 50 200 70] >>] /Contents ");
    objects[3 + 2 * page] = objects[3 + 2 * page].replace(" /Contents ", &with);
}

/// Write something more on a page, counted from 0. `resources` that name /Font replace the page's own.
pub fn add_to_page(objects: &mut [String], page: usize, resources: &str, content: &str) {
    let own = "/Font << /F1 3 0 R >>";
    let all = if resources.contains("/Font <<") && resources.contains("/F1 ") { resources.to_string() } else { format!("{resources} {own}") };
    objects[3 + 2 * page] = objects[3 + 2 * page].replace(own, &all);
    let before = objects[4 + 2 * page].split_once("stream\n").unwrap().1.trim_end_matches("endstream");
    let content = format!("{before}{content}\n");
    objects[4 + 2 * page] = format!("<< /Length {} >>\nstream\n{content}endstream", content.len());
}

/// Append a new version of one object in an object stream, as programs do that change a PDF. `stream` is
/// a free number, and so is the one after it.
pub fn update(pdf: &[u8], stream: u32, number: u32, object: &str) -> Vec<u8> {
    let mut out = pdf.to_vec();
    let before = list_of(pdf);
    let index = format!("{number} 0 ");
    let (first, length) = (index.len(), index.len() + object.len());
    let at = out.len() as u32;
    out.extend(format!("{stream} 0 obj\n<< /Type /ObjStm /N 1 /First {first} /Length {length} >>\nstream\n{index}{object}\nendstream\nendobj\n").bytes());
    let list = out.len() as u32;
    out.extend(format!("{} 0 obj\n<< /Type /XRef /Size {} /Root 1 0 R /Prev {before} /W [1 4 1] /Index [{number} 1 {stream} 2] /Length 18 >>\nstream\n", stream + 1, stream + 2).bytes());
    for (kind, place) in [(2, stream), (1, at), (1, list)] {
        out.push(kind);
        out.extend(place.to_be_bytes());
        out.push(0);
    }
    out.extend(format!("\nendstream\nendobj\nstartxref\n{list}\n%%EOF\n").bytes());
    out
}

/// The same, with the new version in a second list that the newest one names by /XRefStm.
pub fn hybrid_update(pdf: &[u8], stream: u32, number: u32, object: &str) -> Vec<u8> {
    let mut out = update(pdf, stream, number, object);
    let (before, second) = (list_of(pdf), list_of(&out));
    out.truncate(out.len() - format!("startxref\n{second}\n%%EOF\n").len());
    let list = out.len();
    out.extend(format!("xref\n0 0\ntrailer\n<< /Size {} /Root 1 0 R /Prev {before} /XRefStm {second} >>\nstartxref\n{list}\n%%EOF\n", stream + 2).bytes());
    out
}

/// Where the newest list of the objects stands.
fn list_of(pdf: &[u8]) -> String {
    let end = String::from_utf8_lossy(&pdf[pdf.len() - 30..]).to_string();
    end.split_once("startxref\n").unwrap().1.split('\n').next().unwrap().to_string()
}

/// The same, locked with a password nobody knows.
pub fn build_pdf_locked(pages: &[Vec<String>]) -> Vec<u8> {
    let mut objects = page_objects(pages, false, false);
    let key = "41".repeat(32);
    objects.push(format!("<< /Filter /Standard /V 1 /R 2 /P -4 /O <{key}> /U <{key}> >>"));
    let trailer = format!("/Encrypt {} 0 R /ID [<{key}> <{key}>]", objects.len());
    assemble(&objects, &trailer)
}

fn build(pages: &[Vec<String>], compact: bool, nested: bool) -> Vec<u8> {
    assemble(&page_objects(pages, compact, nested), "")
}

fn page_objects(pages: &[Vec<String>], compact: bool, nested: bool) -> Vec<String> {
    let n = pages.len();
    // Object numbering: 1 catalog, 2 pages, 3 font, then (page, content) pairs.
    let mut objects: Vec<String> = Vec::new();
    objects.push("<< /Type /Catalog /Pages 2 0 R >>".to_string());
    let kids: Vec<String> = (0..n).map(|i| format!("{} 0 R", 4 + i * 2)).collect();
    let root_kids = if nested { format!("{} 0 R", 4 + 2 * n) } else { kids.join(" ") };
    objects.push(format!("<< /Type /Pages /Kids [{root_kids}] /Count {n} >>"));
    objects.push("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".to_string());
    for (i, lines) in pages.iter().enumerate() {
        let content_id = 5 + i * 2;
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R >> >> /Contents {content_id} 0 R >>"
        ));
        let mut stream = String::new();
        for (j, line) in lines.iter().enumerate() {
            let y = 750 - (j as i32) * 13;
            stream.push_str(&format!("BT /F1 10 Tf 1 0 0 1 50 {y} Tm ({}) Tj ET\n", escape(line)));
        }
        objects.push(format!("<< /Length {} >>\nstream\n{}endstream", stream.len(), stream));
    }
    if nested {
        objects.push(format!("<< /Type /Pages /Parent 2 0 R /Kids [{}] /Count {n} >>", kids.join(" ")));
    }
    if compact {
        objects = objects.iter().map(|body| body.replace("/Type /", "/Type/")).collect();
    }
    objects
}

/// Write numbered objects out as a file. `trailer` goes into the trailer dictionary.
fn assemble(objects: &[String], trailer: &str) -> Vec<u8> {
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (i, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{}\nendobj\n", i + 1, body).as_bytes());
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
    for off in &offsets {
        out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!("trailer\n<< /Size {} /Root 1 0 R {trailer} >>\nstartxref\n{}\n%%EOF\n", objects.len() + 1, xref).as_bytes(),
    );
    out
}
