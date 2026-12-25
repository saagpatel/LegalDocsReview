//! Whether the fonts of a page say which letters they show.
//!
//! A font may number its glyphs ("g1", "g2") in the order a file uses them. The PDF library then gives
//! some letter for each number, so "1,450" and "9,450" can come out the same. Such a font is not trusted,
//! and neither is one that is built in its own way or cannot be looked at.

use std::collections::HashSet;

use pdf_extract::{Dictionary, Document, Object, ObjectId};

/// Glyph names that say a letter, as the library knows them. One that is missing here only costs a note.
const KNOWN: &str = "space nbspace exclam quotedbl numbersign dollar percent ampersand quotesingle quoteright quoteleft parenleft parenright \
asterisk plus comma hyphen sfthyphen minus period slash zero one two three four five six seven eight nine colon semicolon less equal \
greater question at bracketleft backslash bracketright asciicircum underscore grave braceleft bar braceright asciitilde exclamdown \
cent sterling currency yen Euro brokenbar section dieresis copyright ordfeminine guillemotleft guillemotright guilsinglleft guilsinglright \
logicalnot registered macron degree plusminus acute mu paragraph periodcentered cedilla ordmasculine onequarter onehalf \
threequarters onesuperior twosuperior threesuperior questiondown AE Aacute Acircumflex Adieresis Agrave Aring Atilde Ccedilla \
Eacute Ecircumflex Edieresis Egrave Eth Iacute Icircumflex Idieresis Igrave Ntilde Oacute Ocircumflex Odieresis Ograve Oslash \
Otilde Thorn Uacute Ucircumflex Udieresis Ugrave Yacute multiply divide germandbls ae aacute acircumflex adieresis agrave aring atilde \
ccedilla eacute ecircumflex edieresis egrave eth iacute icircumflex idieresis igrave ntilde oacute ocircumflex odieresis ograve \
oslash otilde thorn uacute ucircumflex udieresis ugrave yacute ydieresis Ydieresis dotlessi Lslash lslash OE oe Scaron scaron \
Zcaron zcaron florin circumflex caron breve dotaccent ring ogonek tilde hungarumlaut endash emdash quotesinglbase \
quotedblleft quotedblright quotedblbase dagger daggerdbl bullet ellipsis perthousand fraction trademark ff fi fl ffi ffl";

fn is_known(name: &[u8]) -> bool {
    let letter = |name: &[u8]| name.len() == 1 && name[0].is_ascii_alphabetic();
    // ".notdef" fills the places nothing uses.
    name == b".notdef" || letter(name) || KNOWN.split(' ').any(|known| known.as_bytes() == name)
}

/// The entry of a dictionary, followed to where it stands. An entry that is null is none.
pub(super) fn entry<'a>(doc: &'a Document, of: &'a Dictionary, key: &[u8]) -> Option<&'a Object> {
    let (_, object) = doc.dereference(of.get(key).ok()?).ok()?;
    (!object.is_null()).then_some(object)
}

fn dictionary<'a>(doc: &'a Document, of: &'a Dictionary, key: &[u8]) -> Option<&'a Dictionary> {
    entry(doc, of, key)?.as_dict().ok()
}

fn is_trusted(doc: &Document, font: &Dictionary) -> bool {
    let kind = entry(doc, font, b"Subtype").and_then(|k| k.as_name().ok()).unwrap_or_default();
    // The library gives nothing at all for a nameless letter of a composite font, which is noticed there.
    if kind == b"Type0" || entry(doc, font, b"ToUnicode").is_some_and(|map| map.as_stream().is_ok()) {
        return true;
    }
    let descriptor = dictionary(doc, font, b"FontDescriptor");
    let has = |key: &[u8]| descriptor.is_some_and(|d| entry(doc, d, key).is_some());
    let embedded = has(b"FontFile") || has(b"FontFile2") || has(b"FontFile3");
    let symbolic = descriptor.and_then(|d| entry(doc, d, b"Flags")?.as_i64().ok()).is_some_and(|flags| flags & 4 != 0);
    let own_letters = kind == b"Type3" || embedded || symbolic;
    let encoding = match entry(doc, font, b"Encoding") {
        None => return !own_letters,
        Some(Object::Name(_)) => return kind != b"Type3",
        Some(Object::Dictionary(encoding)) => encoding,
        Some(_) => return false,
    };
    match entry(doc, encoding, b"Differences") {
        None => !own_letters || (kind != b"Type3" && encoding.has(b"BaseEncoding")),
        Some(Object::Array(names)) => names.iter().all(|name| match doc.dereference(name) {
            Ok((_, Object::Name(name))) => is_known(name),
            Ok((_, Object::Integer(_))) => true,
            _ => false,
        }),
        Some(_) => false,
    }
}

/// Whether all fonts that a page can use, also inside its forms, say which letters they show.
pub(super) fn all_trusted(doc: &Document, page: ObjectId) -> bool {
    let Ok(mut node) = doc.get_dictionary(page) else { return false };
    // Resources may stand further up in the page tree, whose depth was not checked yet.
    let mut levels = 0;
    let resources = loop {
        if let Some(resources) = entry(doc, node, b"Resources") {
            break resources;
        }
        levels += 1;
        match dictionary(doc, node, b"Parent") {
            Some(parent) if levels < 64 => node = parent,
            Some(_) => return false,
            None => return true,
        }
    };
    let Ok(resources) = resources.as_dict() else { return false };
    let (mut open, mut seen) = (vec![resources], HashSet::new());
    while let Some(resources) = open.pop() {
        if let Some(fonts) = entry(doc, resources, b"Font") {
            let Ok(fonts) = fonts.as_dict() else { return false };
            let trusted = |(_, font): (&Vec<u8>, &Object)| {
                doc.dereference(font).ok().and_then(|(_, font)| font.as_dict().ok()).is_some_and(|font| is_trusted(doc, font))
            };
            if !fonts.iter().all(trusted) {
                return false;
            }
        }
        for (_, form) in dictionary(doc, resources, b"XObject").into_iter().flat_map(|forms| forms.iter()) {
            let Ok((id, form)) = doc.dereference(form) else { continue };
            // A form may hold itself.
            if id.is_some_and(|id| !seen.insert(id)) {
                continue;
            }
            open.extend(form.as_stream().ok().and_then(|form| dictionary(doc, &form.dict, b"Resources")));
        }
    }
    true
}
