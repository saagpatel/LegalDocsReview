//! Whether the text of a page can be vouched for.
//!
//! The PDF library leaves some text out without a word: behind an inline image, in a damaged stream, or
//! written with a command it does not know. For a letter its font does not explain it may even give
//! another one. So this goes over the page again and accepts only what is known to be read whole.
//! `None` stands for everything else, also where nothing may be missing at all.

use std::collections::HashMap;
use std::rc::Rc;

use pdf_extract::content::Content;
use pdf_extract::{Dictionary, Document, Object, ObjectId, Stream};

/// Commands that show no text and hide none. Those for a colour may name a pattern, which can hold text.
const PLAIN: [&str; 53] = [
    "cm", "w", "J", "j", "M", "d", "ri", "i", "m", "l", "c", "v", "y", "h", "re", "S", "s", "f", "F", "f*", "B", "B*", "b", "b*", "n", "W", "W*",
    "CS", "cs", "SC", "sc", "G", "g", "RG", "rg", "K", "k", "sh", "BT", "ET", "Tc", "Tw", "Tz", "TL", "Ts", "Td", "TD", "Tm", "T*", "BMC", "EMC", "BX", "EX",
];

/// The fonts of a document that were looked at, so that a big letter table is read only once.
pub(super) type Fonts = HashMap<ObjectId, Option<Rc<Font>>>;

pub(super) fn page(doc: &Document, page: ObjectId, fonts: &mut Fonts) -> Option<()> {
    let page_entries = doc.get_dictionary(page).ok()?;
    let Ok(contents) = page_entries.get(b"Contents") else { return Some(()) };
    match doc.dereference(contents).ok()?.1 {
        Object::Array(parts) => parts.iter().try_for_each(|part| whole(stream(doc, part)?).map(|_| ()))?,
        _ => whole(stream(doc, contents)?).map(|_| ())?,
    }
    let mut node = page_entries;
    let resources = loop {
        if let Some(resources) = dictionary(doc, node, b"Resources") {
            break resources;
        }
        node = dictionary(doc, node, b"Parent")?;
    };
    walk(doc, &doc.get_page_content(page).ok()?, resources, fonts)
}

fn walk(doc: &Document, content: &[u8], resources: &Dictionary, fonts: &mut Fonts) -> Option<()> {
    // The library stops at the first thing it cannot read, and keeps what it has.
    const END: &str = "LdrEnd";
    if content.windows(END.len()).any(|word| word == END.as_bytes()) {
        return None;
    }
    let mut operations = Content::decode(&[content, b"\n", END.as_bytes()].concat()).ok()?.operations;
    let last = operations.pop()?;
    if last.operator != END || !last.operands.is_empty() {
        return None;
    }
    let (mut font, mut saved): (Option<Rc<Font>>, _) = (None, vec![]);
    for operation in &operations {
        let show = |codes: &[u8]| font.as_ref()?.explains(codes).then_some(());
        match (operation.operator.as_str(), operation.operands.as_slice()) {
            ("q", []) => saved.push(font.clone()),
            ("Q", []) => font = saved.pop()?,
            ("Tf", [Object::Name(name), _]) => {
                let (id, found) = doc.dereference(dictionary(doc, resources, b"Font")?.get(name).ok()?).ok()?;
                let new = || Font::new(doc, found.as_dict().ok()?).map(Rc::new);
                font = match id {
                    Some(id) => fonts.entry(id).or_insert_with(new).clone(),
                    None => new(),
                };
            }
            ("Tj", [Object::String(codes, _)]) => show(codes)?,
            ("TJ", [Object::Array(items)]) => {
                for item in items {
                    match item {
                        Object::String(codes, _) => show(codes)?,
                        Object::Integer(_) | Object::Real(_) => {}
                        _ => return None,
                    }
                }
            }
            // The others show no letters, such as those behind a scan.
            ("Tr", [Object::Integer(0..=2)]) => {}
            ("Do", [Object::Name(name)]) => drawing(doc, dictionary(doc, resources, b"XObject")?.get(name).ok()?, resources, fonts)?,
            ("gs", [Object::Name(name)]) => {
                // A mask may hold text, and a font set here is not noticed by the library.
                let state = dictionary(doc, dictionary(doc, resources, b"ExtGState")?, name)?;
                let no_mask = state.get(b"SMask").map_or(true, |mask| mask.as_name().is_ok_and(|name| name == b"None"));
                (no_mask && !state.has(b"Font")).then_some(())?;
            }
            ("SCN" | "scn", colour) if !colour.iter().any(|part| part.as_name().is_ok()) => {}
            // "OC" marks a part that can be switched off.
            ("BDC", [Object::Name(tag), _]) if tag != b"OC" => {}
            (plain, _) if PLAIN.contains(&plain) => {}
            _ => return None,
        }
    }
    Some(())
}

fn drawing(doc: &Document, object: &Object, resources: &Dictionary, fonts: &mut Fonts) -> Option<()> {
    let object = stream(doc, object)?;
    if object.dict.has(b"OC") {
        return None;
    }
    match object.dict.get(b"Subtype").ok()?.as_name().ok()? {
        // The library takes the bytes of a picture for commands too, and could read text where none is.
        b"Image" => {
            let commands = Content::decode(&object.content).ok()?.operations;
            (!commands.iter().any(|command| matches!(command.operator.as_str(), "Tj" | "TJ" | "Do"))).then_some(())
        }
        // One that holds itself has ended the library's own reading before.
        b"Form" => walk(doc, &whole(object)?, dictionary(doc, &object.dict, b"Resources").unwrap_or(resources), fonts),
        _ => None,
    }
}

pub(super) struct Font {
    /// The letters of a code in UTF-16, as the file's own table gives them.
    table: HashMap<u32, Vec<u8>>,
    /// Codes that are not in the table have the letters of an encoding that every reader knows.
    standard: bool,
    /// Two bytes make a code.
    wide: bool,
}

impl Font {
    fn new(doc: &Document, font: &Dictionary) -> Option<Font> {
        let name = |key: &[u8]| doc.dereference(font.get(key).ok()?).ok()?.1.as_name().ok();
        let table = match font.get(b"ToUnicode") {
            Ok(table) => adobe_cmap_parser::get_unicode_map(&whole(stream(doc, table)?)?).ok()?,
            Err(_) => HashMap::new(),
        };
        match name(b"Subtype")? {
            b"Type0" => (name(b"Encoding")? == b"Identity-H").then_some(Font { table, standard: false, wide: true }),
            b"Type1" | b"TrueType" => {
                // A font with signs of its own does not go by the encoding.
                let own_signs = match font.get(b"FontDescriptor") {
                    Ok(_) => dictionary(doc, font, b"FontDescriptor")?.get(b"Flags").ok()?.as_i64().ok()? & 4 != 0,
                    Err(_) => [b"Symbol".as_slice(), b"ZapfDingbats"].iter().any(|own| name(b"BaseFont").is_none_or(|font| font.ends_with(own))),
                };
                let standard = !own_signs && matches!(name(b"Encoding"), Some(b"WinAnsiEncoding" | b"MacRomanEncoding"));
                Some(Font { table, standard, wide: false })
            }
            // The letters of the others are drawings, which may hold text.
            _ => None,
        }
    }

    fn explains(&self, codes: &[u8]) -> bool {
        let size = if self.wide { 2 } else { 1 };
        codes.len().is_multiple_of(size)
            && codes.chunks(size).all(|code| {
                let code = code.iter().fold(0, |code, byte| code << 8 | u32::from(*byte));
                self.table.get(&code).map_or(self.standard && code >= 0x20 && code != 0x7F, |letters| is_told(letters))
            })
    }
}

/// Whether a table says which letters these are: not none, no sign that no font draws, and none from the
/// range that means what each font likes. The two bullets of the Symbol fonts are known, and macOS writes
/// a line break as a letter.
fn is_told(letters: &[u8]) -> bool {
    let units: Vec<u16> = letters.chunks(2).map(|unit| unit.iter().fold(0, |all, byte| all << 8 | u16::from(*byte))).collect();
    let odd = |c: char| (c.is_control() && !matches!(c, '\t' | '\n' | '\r')) || (matches!(c, '\u{E000}'..='\u{F8FF}' | '\u{FFFD}') && !matches!(c, '\u{F0A7}' | '\u{F0B7}'));
    String::from_utf16(&units).is_ok_and(|letters| !letters.is_empty() && !letters.contains(odd))
}

/// The bytes of a stream, when all of them are there. The length of one that is not packed must have been
/// known at once: with a position left the library cut it out later, or not at all. The library keeps what it has of a damaged one, so
/// the checksum behind the packed bytes must fit. Only one way of packing has it, the usual one.
fn whole(stream: &Stream) -> Option<Vec<u8>> {
    if !stream.dict.has(b"Filter") {
        return stream.start_position.is_none().then(|| stream.content.clone());
    }
    // The library leaves out some of the ways to unpack that stand here.
    if stream.dict.has(b"DecodeParms") {
        return None;
    }
    let bytes = stream.decompressed_content().ok()?;
    let (a, b) = bytes.iter().fold((1, 0), |(a, b), byte| {
        let a = (a + u32::from(*byte)) % 65521;
        (a, (b + a) % 65521)
    });
    // A line break may stand behind it.
    let end = &stream.content[stream.content.len().saturating_sub(6)..];
    end.windows(4).any(|sum| sum == (b << 16 | a).to_be_bytes()).then_some(bytes)
}

fn stream<'a>(doc: &'a Document, object: &'a Object) -> Option<&'a Stream> {
    doc.dereference(object).ok()?.1.as_stream().ok()
}

fn dictionary<'a>(doc: &'a Document, of: &'a Dictionary, key: &[u8]) -> Option<&'a Dictionary> {
    doc.dereference(of.get(key).ok()?).ok()?.1.as_dict().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testsupport::pdfgen::{add_to_page, build_pdf_edited};

    /// A page of ordinary text with something more on it. `objects` start with number 6.
    fn with(resources: &str, content: &str, objects: &[String]) -> Document {
        let lines: Vec<String> = (0..9).map(|n| format!("{n}. The Tenant shall pay the rent on the first day of each month.")).collect();
        let pdf = build_pdf_edited(&[lines], |all| {
            add_to_page(all, 0, resources, content);
            all.extend_from_slice(objects);
        });
        Document::load_mem(&pdf).unwrap()
    }

    fn is_known(doc: &Document) -> bool {
        page(doc, doc.get_pages()[&1], &mut Fonts::new()).is_some()
    }

    fn a_stream(entries: &str, content: &str) -> String {
        format!("<< {entries} /Length {} >>\nstream\n{content}\nendstream", content.len())
    }

    #[test]
    fn only_commands_that_are_read_are_vouched_for() {
        let resources = "/XObject << /Form 6 0 R /Quote 7 0 R /Layer 8 0 R /Image 9 0 R /Words 10 0 R >> /ExtGState << /Plain << /ca 1 /SMask /None >> /Mask << /SMask << /G 7 0 R >> >> /Font << /Font [3 0 R 9] >> >>";
        let objects = [
            a_stream("/Type /XObject /Subtype /Form /BBox [0 0 9 9]", "BT /F1 9 Tf (1,450) Tj ET"),
            a_stream("/Type /XObject /Subtype /Form /BBox [0 0 9 9]", "BT /F1 9 Tf (1,450) ' ET"),
            a_stream("/Type /XObject /Subtype /Form /BBox [0 0 9 9] /OC << >>", "BT /F1 9 Tf (1,450) Tj ET"),
            a_stream("/Type /XObject /Subtype /Image /Width 1 /Height 1 /BitsPerComponent 8 /ColorSpace /DeviceGray", "x"),
            a_stream("/Type /XObject /Subtype /Image /Width 9 /Height 1 /BitsPerComponent 8 /ColorSpace /DeviceGray", "(1,450) Tj"),
        ];
        let known = |content: &str| is_known(&with(resources, content, &objects));
        for content in [
            "",
            "BT /F1 9 Tf [(1,) -20 (450)] TJ ET",
            "q BT /F1 9 Tf 2 Tr (1,450) Tj ET Q",
            "0 0 1 rg 1 0 0 1 9 9 cm 0 0 5 5 re f*",
            "/P << /MCID 0 >> BDC BT /F1 9 Tf (1,450) Tj ET EMC",
            "/Form Do /Image Do /Plain gs",
        ] {
            assert!(known(content), "{content}");
        }
        for content in [
            "BT /F1 9 Tf (1,450) ' ET",
            "BT /F1 9 Tf 0 0 (1,450) \" ET",
            "BI /W 1 /H 1 /BPC 8 /CS /G ID x EI BT /F1 9 Tf (1,450) Tj ET",
            "0 0 5 5 re \u{1} f BT /F1 9 Tf (1,450) Tj ET",
            "BT /F1 9 Tf (1,450",
            "BT /F1 9 Tf (1,450)",
            "BT /F1 9 Tf 3 Tr (1,450) Tj ET",
            "/OC /Layer BDC BT /F1 9 Tf (1,450) Tj ET EMC",
            "/Pattern cs /Tiles scn 0 0 5 5 re f",
            "/Quote Do",
            "/Layer Do",
            "/Gone Do",
            "/Words Do",
            "LdrEnd \u{1} BT /F1 9 Tf (1,450) Tj ET",
            "/Mask gs",
            "/Font gs",
            "Q BT /F1 9 Tf (1,450) Tj ET",
        ] {
            assert!(!known(content), "{content}");
        }
    }

    #[test]
    fn only_letters_that_the_font_explains_are_vouched_for() {
        let table = |entries: &str| a_stream("", &format!("/CIDInit /ProcSet findresource begin begincmap {entries} endcmap end"));
        let known = |font: &str, content: &str, table: &str| {
            let font = format!("/XObject << >> /Font << /F2 << /Type /Font {font} >> /F1 3 0 R >>");
            is_known(&with(&font, &format!("BT /F2 9 Tf {content} Tj ET"), &[table.to_string()]))
        };
        let simple = |rest: &str| format!("/BaseFont /Odd /Subtype /TrueType /FirstChar 65 /LastChar 66 /Widths [500 500] {rest}");
        let wide = |rest: &str| format!("/BaseFont /Odd /Subtype /Type0 /DescendantFonts [<< /Type /Font /Subtype /CIDFontType2 >>] {rest}");
        let both = table("2 beginbfchar <41> <0031> <42> <0039> endbfchar");
        let one = table("1 beginbfchar <41> <0031> endbfchar");
        let own_range = table("2 beginbfchar <41> <0031> <42> <F731> endbfchar");
        let bullet = table("2 beginbfchar <41> <0031> <42> <F0B7> endbfchar");
        let line_break = table("2 beginbfchar <41> <0031> <42> <000A> endbfchar");
        let null = table("2 beginbfchar <41> <0031> <42> <0000> endbfchar");
        let nothing = table("2 beginbfchar <41> <0031> <42> <> endbfchar");
        let from_null = table("1 beginbfrange <0000> <0002> <0030> endbfrange");
        let two_bytes = table("1 beginbfrange <0001> <0002> <0031> endbfrange");
        let signs = "/FontDescriptor << /Type /FontDescriptor /Flags 4 >>";
        for (font, content, table) in [
            (simple("/Encoding /WinAnsiEncoding"), "(AB)", &one),
            (simple("/Encoding /MacRomanEncoding /FontDescriptor << /Flags 32 >>"), "(AB)", &one),
            (simple(&format!("/ToUnicode 6 0 R {signs}")), "(AB)", &both),
            (simple(&format!("/ToUnicode 6 0 R {signs}")), "(A)", &one),
            (simple("/ToUnicode 6 0 R"), "(AB)", &bullet),
            (simple("/ToUnicode 6 0 R"), "(AB)", &line_break),
            (simple("/ToUnicode 6 0 R /Encoding /WinAnsiEncoding"), "(AB)", &one),
            (wide("/Encoding /Identity-H /ToUnicode 6 0 R"), "<00010002>", &two_bytes),
        ] {
            assert!(known(&font, content, table), "{font} {content} {table}");
        }
        for (font, content, table) in [
            (simple("/ToUnicode 6 0 R"), "(AB)", &one),
            (simple("/ToUnicode 6 0 R"), "(AB)", &own_range),
            (simple("/ToUnicode 6 0 R"), "(AB)", &null),
            (simple("/ToUnicode 6 0 R"), "(AB)", &nothing),
            (simple("/ToUnicode 6 0 R /Encoding << /Differences [65 /g1 /g2] >>"), "(AB)", &one),
            (simple("/Encoding << /Differences [65 /g1 /g2] >>"), "(AB)", &one),
            (simple(""), "(AB)", &one),
            (simple("/Encoding /WinAnsiEncoding").replace("/Subtype", "/BaseFont /AAAAAA+Symbol /Subtype"), "(AB)", &one),
            (simple("/Encoding /WinAnsiEncoding").replace("/Subtype", "/BaseFont /ZapfDingbats /Subtype"), "(AB)", &one),
            (simple("/Encoding /WinAnsiEncoding"), "(A\\001)", &one),
            (simple("/Encoding /MacRomanEncoding"), "(A\\177)", &one),
            (simple(&format!("/Encoding /WinAnsiEncoding {signs}")), "(AB)", &one),
            (simple("/ToUnicode 6 0 R").replace("TrueType", "Type3"), "(AB)", &both),
            (wide("/Encoding /Identity-H"), "<00010002>", &two_bytes),
            (wide("/Encoding /Identity-H /ToUnicode 6 0 R"), "<00010003>", &two_bytes),
            (wide("/Encoding /Identity-H /ToUnicode 6 0 R"), "<000100>", &from_null),
            (wide("/Encoding 6 0 R /ToUnicode 6 0 R"), "<00010002>", &two_bytes),
        ] {
            assert!(!known(&font, content, table), "{font} {content} {table}");
        }
    }

    #[test]
    fn a_font_is_looked_at_once_for_all_pages() {
        let doc = Document::load_mem(&build_pdf_edited(&[vec!["One".to_string()], vec!["Two".to_string()]], |_| {})).unwrap();
        let mut fonts = Fonts::new();
        for (_, id) in doc.get_pages() {
            page(&doc, id, &mut fonts).unwrap();
        }
        assert_eq!(fonts.keys().collect::<Vec<_>>(), [&(3, 0)]);
    }

    #[test]
    fn an_unpacked_stream_needs_its_length() {
        for (length, known) in [("/Length", true), ("/Lengte", false)] {
            let pdf = build_pdf_edited(&[vec!["Rent 1,450".to_string()]], |all| all[4] = all[4].replace("/Length", length));
            assert_eq!(is_known(&Document::load_mem(&pdf).unwrap()), known, "{length}");
        }
    }

    #[test]
    fn a_stream_that_is_damaged_or_packed_in_another_way_is_not_vouched_for() {
        let mut doc = with("", "", &[]);
        let packed = |doc: &mut Document, change: &dyn Fn(&mut Stream)| {
            let Object::Stream(stream) = doc.objects.get_mut(&(5, 0)).unwrap() else { panic!() };
            change(stream);
        };
        packed(&mut doc, &|stream| stream.compress().unwrap());
        assert!(doc.objects[&(5, 0)].as_stream().unwrap().dict.has(b"Filter") && is_known(&doc));
        packed(&mut doc, &|stream| stream.content.extend(b"\r\n"));
        assert!(is_known(&doc), "a line break behind it");

        let mut cut = doc.clone();
        packed(&mut cut, &|stream| stream.content.truncate(stream.content.len() - 20));
        assert!(!is_known(&cut));
        let mut wrong = doc.clone();
        packed(&mut wrong, &|stream| *stream.content.iter_mut().nth_back(2).unwrap() ^= 1);
        assert!(!is_known(&wrong), "another checksum");
        for (key, value) in [("Filter", Object::from("RunLengthDecode")), ("DecodeParms", pdf_extract::dictionary! { "Predictor" => 2 }.into())] {
            let mut other = doc.clone();
            packed(&mut other, &|stream| stream.dict.set(key, value.clone()));
            assert!(!is_known(&other), "{key}");
        }
        for (parts, known) in [(vec![(5, 0)], true), (vec![(5, 0), (99, 0)], false)] {
            let mut listed = doc.clone();
            let parts: Vec<Object> = parts.into_iter().map(Object::Reference).collect();
            listed.get_object_mut((4, 0)).unwrap().as_dict_mut().unwrap().set("Contents", parts);
            assert_eq!(is_known(&listed), known);
        }
        doc.objects.remove(&(5, 0));
        assert!(!is_known(&doc));
    }
}
