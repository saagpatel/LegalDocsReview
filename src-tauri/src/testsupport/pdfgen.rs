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

fn build(pages: &[Vec<String>], compact: bool, nested: bool) -> Vec<u8> {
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
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (i, body) in objects.iter().enumerate() {
        let body = if compact { body.replace("/Type /", "/Type/") } else { body.clone() };
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n{}\nendobj\n", i + 1, body).as_bytes());
    }
    let xref = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
    for off in &offsets {
        out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n", objects.len() + 1, xref).as_bytes(),
    );
    out
}
