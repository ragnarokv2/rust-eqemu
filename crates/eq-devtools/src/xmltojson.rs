//! `utils/xmltojson` (Go, with the library `github.com/basgys/goxml2json` 1.1.0): the
//! `eqemu_config.xml` of an old server folder as `eqemu_config.json`.
//!
//! The XML is read the way Go's `encoding/xml` reads it for that library: the reading stops without a
//! message at the first thing that is not XML, and an element only counts once its end tag is read. An
//! element becomes an object of its attributes (`-name`) and child elements, or a string of its text
//! when it has neither; children of one name become an array.
//!
//! Differences from the Go:
//! * the members of an object are in the order of the XML (the Go writes them in the order of a Go
//!   map, which changes from run to run);
//! * the encodings read are UTF-8 and windows-1252 (which `ISO-8859-1`, `latin1` and `us-ascii` name
//!   too); at another `encoding=` the reading stops (with a message when `<server>` was not read by
//!   then), where the Go converts the encodings its `charset` package knows;
//! * what is trimmed off a text goes by the Unicode tables of the `regex` crate, not by those of the Go
//!   the tool was built with: a code point only one of the two tables has assigned is trimmed by one
//!   and kept by the other.

/// `xj.Node`
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Node {
    /// (name, the elements of that name), in the order the names first came
    pub children: Vec<(String, Vec<Node>)>,
    pub data: String,
}

impl Node {
    fn add_child(&mut self, name: &str, c: Node) {
        match self.children.iter_mut().find(|(n, _)| n == name) {
            Some((_, list)) => list.push(c),
            None => self.children.push((name.to_string(), vec![c])),
        }
    }
    pub fn get(&self, name: &str) -> Option<&Vec<Node>> {
        self.children
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, l)| l)
    }
    fn get_mut(&mut self, name: &str) -> Option<&mut Vec<Node>> {
        self.children
            .iter_mut()
            .find(|(n, _)| n == name)
            .map(|(_, l)| l)
    }
}

// ---- the XML reader ----------------------------------------------------------------------------------

enum Token {
    Start(String, Vec<(String, String)>, bool),
    End,
    Text(String),
    /// a comment, a processing instruction or a directive
    Other,
}

struct Reader {
    b: Vec<u8>,
    i: usize,
    /// the names of the open elements, as written
    open: Vec<String>,
}

/// The labels the WHATWG list gives windows-1252.
const WINDOWS_1252: [&str; 17] = [
    "ansi_x3.4-1968",
    "ascii",
    "cp1252",
    "cp819",
    "csisolatin1",
    "ibm819",
    "iso-8859-1",
    "iso-ir-100",
    "iso8859-1",
    "iso88591",
    "iso_8859-1",
    "iso_8859-1:1987",
    "l1",
    "latin1",
    "us-ascii",
    "windows-1252",
    "x-cp1252",
];

/// 0x80 to 0x9f of windows-1252.
const HIGH_1252: [u32; 32] = [
    0x20AC, 0x81, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039,
    0x0152, 0x8D, 0x017D, 0x8F, 0x90, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014,
    0x02DC, 0x2122, 0x0161, 0x203A, 0x0153, 0x9D, 0x017E, 0x0178,
];

/// `procInst` of encoding/xml: the value of `param="..."` in the text of `<?xml ... ?>`.
fn proc_inst(param: &str, s: &[u8]) -> Vec<u8> {
    let param = format!("{param}=").into_bytes();
    let (mut i, mut sep) = (0, None);
    while i < s.len() {
        let sub = &s[i..];
        let Some(k) = sub.windows(param.len()).position(|w| w == param) else {
            return Vec::new();
        };
        if param.len() + k >= sub.len() {
            return Vec::new();
        }
        i += param.len() + k + 1;
        let c = sub[param.len() + k];
        if c == b'\'' || c == b'"' {
            sep = Some(c);
            break;
        }
    }
    let (Some(sep), Some(rest)) = (sep, s.get(i..)) else {
        return Vec::new();
    };
    match rest.iter().position(|&b| b == sep) {
        Some(j) => rest[..j].to_vec(),
        None => Vec::new(),
    }
}

/// The characters a name may start with (XML 1.0, appendix B: `Letter`, `_`, `:`), as (first, last,
/// step) ranges: the table `first` of Go's encoding/xml.
const NAME_FIRST: [(u32, u32, u32); 185] = [
    (0x3A, 0x3A, 1),
    (0x41, 0x5A, 1),
    (0x5F, 0x5F, 1),
    (0x61, 0x7A, 1),
    (0xC0, 0xD6, 1),
    (0xD8, 0xF6, 1),
    (0xF8, 0xFF, 1),
    (0x100, 0x131, 1),
    (0x134, 0x13E, 1),
    (0x141, 0x148, 1),
    (0x14A, 0x17E, 1),
    (0x180, 0x1C3, 1),
    (0x1CD, 0x1F0, 1),
    (0x1F4, 0x1F5, 1),
    (0x1FA, 0x217, 1),
    (0x250, 0x2A8, 1),
    (0x2BB, 0x2C1, 1),
    (0x386, 0x386, 1),
    (0x388, 0x38A, 1),
    (0x38C, 0x38C, 1),
    (0x38E, 0x3A1, 1),
    (0x3A3, 0x3CE, 1),
    (0x3D0, 0x3D6, 1),
    (0x3DA, 0x3E0, 2),
    (0x3E2, 0x3F3, 1),
    (0x401, 0x40C, 1),
    (0x40E, 0x44F, 1),
    (0x451, 0x45C, 1),
    (0x45E, 0x481, 1),
    (0x490, 0x4C4, 1),
    (0x4C7, 0x4C8, 1),
    (0x4CB, 0x4CC, 1),
    (0x4D0, 0x4EB, 1),
    (0x4EE, 0x4F5, 1),
    (0x4F8, 0x4F9, 1),
    (0x531, 0x556, 1),
    (0x559, 0x559, 1),
    (0x561, 0x586, 1),
    (0x5D0, 0x5EA, 1),
    (0x5F0, 0x5F2, 1),
    (0x621, 0x63A, 1),
    (0x641, 0x64A, 1),
    (0x671, 0x6B7, 1),
    (0x6BA, 0x6BE, 1),
    (0x6C0, 0x6CE, 1),
    (0x6D0, 0x6D3, 1),
    (0x6D5, 0x6D5, 1),
    (0x6E5, 0x6E6, 1),
    (0x905, 0x939, 1),
    (0x93D, 0x93D, 1),
    (0x958, 0x961, 1),
    (0x985, 0x98C, 1),
    (0x98F, 0x990, 1),
    (0x993, 0x9A8, 1),
    (0x9AA, 0x9B0, 1),
    (0x9B2, 0x9B2, 1),
    (0x9B6, 0x9B9, 1),
    (0x9DC, 0x9DD, 1),
    (0x9DF, 0x9E1, 1),
    (0x9F0, 0x9F1, 1),
    (0xA05, 0xA0A, 1),
    (0xA0F, 0xA10, 1),
    (0xA13, 0xA28, 1),
    (0xA2A, 0xA30, 1),
    (0xA32, 0xA33, 1),
    (0xA35, 0xA36, 1),
    (0xA38, 0xA39, 1),
    (0xA59, 0xA5C, 1),
    (0xA5E, 0xA5E, 1),
    (0xA72, 0xA74, 1),
    (0xA85, 0xA8B, 1),
    (0xA8D, 0xA8D, 1),
    (0xA8F, 0xA91, 1),
    (0xA93, 0xAA8, 1),
    (0xAAA, 0xAB0, 1),
    (0xAB2, 0xAB3, 1),
    (0xAB5, 0xAB9, 1),
    (0xB05, 0xB0C, 1),
    (0xB0F, 0xB10, 1),
    (0xB13, 0xB28, 1),
    (0xB2A, 0xB30, 1),
    (0xB32, 0xB33, 1),
    (0xB36, 0xB39, 1),
    (0xB3D, 0xB3D, 1),
    (0xB5C, 0xB5D, 1),
    (0xB5F, 0xB61, 1),
    (0xB85, 0xB8A, 1),
    (0xB8E, 0xB90, 1),
    (0xB92, 0xB95, 1),
    (0xB99, 0xB9A, 1),
    (0xB9C, 0xB9C, 1),
    (0xB9E, 0xB9F, 1),
    (0xBA3, 0xBA4, 1),
    (0xBA8, 0xBAA, 1),
    (0xBAE, 0xBB5, 1),
    (0xBB7, 0xBB9, 1),
    (0xC05, 0xC0C, 1),
    (0xC0E, 0xC10, 1),
    (0xC12, 0xC28, 1),
    (0xC2A, 0xC33, 1),
    (0xC35, 0xC39, 1),
    (0xC60, 0xC61, 1),
    (0xC85, 0xC8C, 1),
    (0xC8E, 0xC90, 1),
    (0xC92, 0xCA8, 1),
    (0xCAA, 0xCB3, 1),
    (0xCB5, 0xCB9, 1),
    (0xCDE, 0xCDE, 1),
    (0xCE0, 0xCE1, 1),
    (0xD05, 0xD0C, 1),
    (0xD0E, 0xD10, 1),
    (0xD12, 0xD28, 1),
    (0xD2A, 0xD39, 1),
    (0xD60, 0xD61, 1),
    (0xE01, 0xE2E, 1),
    (0xE30, 0xE30, 1),
    (0xE32, 0xE33, 1),
    (0xE40, 0xE45, 1),
    (0xE81, 0xE82, 1),
    (0xE84, 0xE84, 1),
    (0xE87, 0xE88, 1),
    (0xE8A, 0xE8D, 3),
    (0xE94, 0xE97, 1),
    (0xE99, 0xE9F, 1),
    (0xEA1, 0xEA3, 1),
    (0xEA5, 0xEA7, 2),
    (0xEAA, 0xEAB, 1),
    (0xEAD, 0xEAE, 1),
    (0xEB0, 0xEB0, 1),
    (0xEB2, 0xEB3, 1),
    (0xEBD, 0xEBD, 1),
    (0xEC0, 0xEC4, 1),
    (0xF40, 0xF47, 1),
    (0xF49, 0xF69, 1),
    (0x10A0, 0x10C5, 1),
    (0x10D0, 0x10F6, 1),
    (0x1100, 0x1100, 1),
    (0x1102, 0x1103, 1),
    (0x1105, 0x1107, 1),
    (0x1109, 0x1109, 1),
    (0x110B, 0x110C, 1),
    (0x110E, 0x1112, 1),
    (0x113C, 0x1140, 2),
    (0x114C, 0x1150, 2),
    (0x1154, 0x1155, 1),
    (0x1159, 0x1159, 1),
    (0x115F, 0x1161, 1),
    (0x1163, 0x1169, 2),
    (0x116D, 0x116E, 1),
    (0x1172, 0x1173, 1),
    (0x11AE, 0x11AF, 1),
    (0x11B7, 0x11B8, 1),
    (0x11BA, 0x11BA, 1),
    (0x11BC, 0x11C2, 1),
    (0x11F9, 0x11F9, 1),
    (0x1E00, 0x1E9B, 1),
    (0x1EA0, 0x1EF9, 1),
    (0x1F00, 0x1F15, 1),
    (0x1F18, 0x1F1D, 1),
    (0x1F20, 0x1F45, 1),
    (0x1F48, 0x1F4D, 1),
    (0x1F50, 0x1F57, 1),
    (0x1F5D, 0x1F5D, 1),
    (0x1F5F, 0x1F7D, 1),
    (0x1F80, 0x1FB4, 1),
    (0x1FB6, 0x1FBC, 1),
    (0x1FBE, 0x1FBE, 1),
    (0x1FC2, 0x1FC4, 1),
    (0x1FC6, 0x1FCC, 1),
    (0x1FD0, 0x1FD3, 1),
    (0x1FD6, 0x1FDB, 1),
    (0x1FE0, 0x1FEC, 1),
    (0x1FF2, 0x1FF4, 1),
    (0x1FF6, 0x1FFC, 1),
    (0x2126, 0x2126, 1),
    (0x212A, 0x212B, 1),
    (0x212E, 0x212E, 1),
    (0x2180, 0x2182, 1),
    (0x3007, 0x3007, 1),
    (0x3021, 0x3029, 1),
    (0x3041, 0x3094, 1),
    (0x30A1, 0x30FA, 1),
    (0x3105, 0x312C, 1),
    (0x4E00, 0x9FA5, 1),
    (0xAC00, 0xD7A3, 1),
];

/// The other characters a name may have (`Digit`, `.`, `-`, `CombiningChar`, `Extender`): the table
/// `second` of Go's encoding/xml.
const NAME_REST: [(u32, u32, u32); 109] = [
    (0x2D, 0x2E, 1),
    (0x30, 0x39, 1),
    (0xB7, 0xB7, 1),
    (0x2D0, 0x2D1, 1),
    (0x300, 0x345, 1),
    (0x360, 0x361, 1),
    (0x387, 0x387, 1),
    (0x483, 0x486, 1),
    (0x591, 0x5A1, 1),
    (0x5A3, 0x5B9, 1),
    (0x5BB, 0x5BD, 1),
    (0x5BF, 0x5BF, 1),
    (0x5C1, 0x5C2, 1),
    (0x64B, 0x652, 1),
    (0x660, 0x669, 1),
    (0x670, 0x670, 1),
    (0x6D6, 0x6DC, 1),
    (0x6DD, 0x6DF, 1),
    (0x6E0, 0x6E4, 1),
    (0x6E7, 0x6E8, 1),
    (0x6EA, 0x6ED, 1),
    (0x6F0, 0x6F9, 1),
    (0x901, 0x903, 1),
    (0x93C, 0x93C, 1),
    (0x93E, 0x94C, 1),
    (0x94D, 0x94D, 1),
    (0x951, 0x954, 1),
    (0x962, 0x963, 1),
    (0x966, 0x96F, 1),
    (0x981, 0x983, 1),
    (0x9BC, 0x9BC, 1),
    (0x9BE, 0x9BF, 1),
    (0x9C0, 0x9C4, 1),
    (0x9C7, 0x9C8, 1),
    (0x9CB, 0x9CD, 1),
    (0x9D7, 0x9D7, 1),
    (0x9E2, 0x9E3, 1),
    (0x9E6, 0x9EF, 1),
    (0xA3E, 0xA3F, 1),
    (0xA40, 0xA42, 1),
    (0xA47, 0xA48, 1),
    (0xA4B, 0xA4D, 1),
    (0xA66, 0xA6F, 1),
    (0xA70, 0xA71, 1),
    (0xA81, 0xA83, 1),
    (0xABC, 0xABC, 1),
    (0xABE, 0xAC5, 1),
    (0xAC7, 0xAC9, 1),
    (0xACB, 0xACD, 1),
    (0xAE6, 0xAEF, 1),
    (0xB01, 0xB03, 1),
    (0xB3C, 0xB3C, 1),
    (0xB3E, 0xB43, 1),
    (0xB47, 0xB48, 1),
    (0xB4B, 0xB4D, 1),
    (0xB56, 0xB57, 1),
    (0xB66, 0xB6F, 1),
    (0xB82, 0xB83, 1),
    (0xBBE, 0xBC2, 1),
    (0xBC6, 0xBC8, 1),
    (0xBCA, 0xBCD, 1),
    (0xBD7, 0xBD7, 1),
    (0xBE7, 0xBEF, 1),
    (0xC01, 0xC03, 1),
    (0xC3E, 0xC44, 1),
    (0xC46, 0xC48, 1),
    (0xC4A, 0xC4D, 1),
    (0xC55, 0xC56, 1),
    (0xC66, 0xC6F, 1),
    (0xC82, 0xC83, 1),
    (0xCBE, 0xCC4, 1),
    (0xCC6, 0xCC8, 1),
    (0xCCA, 0xCCD, 1),
    (0xCD5, 0xCD6, 1),
    (0xCE6, 0xCEF, 1),
    (0xD02, 0xD03, 1),
    (0xD3E, 0xD43, 1),
    (0xD46, 0xD48, 1),
    (0xD4A, 0xD4D, 1),
    (0xD57, 0xD57, 1),
    (0xD66, 0xD6F, 1),
    (0xE31, 0xE31, 1),
    (0xE34, 0xE3A, 1),
    (0xE46, 0xE46, 1),
    (0xE47, 0xE4E, 1),
    (0xE50, 0xE59, 1),
    (0xEB1, 0xEB1, 1),
    (0xEB4, 0xEB9, 1),
    (0xEBB, 0xEBC, 1),
    (0xEC6, 0xEC6, 1),
    (0xEC8, 0xECD, 1),
    (0xED0, 0xED9, 1),
    (0xF18, 0xF19, 1),
    (0xF20, 0xF29, 1),
    (0xF35, 0xF39, 2),
    (0xF3E, 0xF3F, 1),
    (0xF71, 0xF84, 1),
    (0xF86, 0xF8B, 1),
    (0xF90, 0xF95, 1),
    (0xF97, 0xF97, 1),
    (0xF99, 0xFAD, 1),
    (0xFB1, 0xFB7, 1),
    (0xFB9, 0xFB9, 1),
    (0x20D0, 0x20DC, 1),
    (0x302A, 0x302F, 1),
    (0x3031, 0x3035, 1),
    (0x3099, 0x309A, 1),
    (0x309D, 0x309E, 1),
    (0x30FC, 0x30FE, 1),
];

fn in_table(table: &[(u32, u32, u32)], c: char) -> bool {
    let n = c as u32;
    table
        .iter()
        .any(|&(lo, hi, step)| (lo..=hi).contains(&n) && (n - lo).is_multiple_of(step))
}

/// `isName`
fn is_name(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(|c| in_table(&NAME_FIRST, c))
        && chars.all(|c| in_table(&NAME_FIRST, c) || in_table(&NAME_REST, c))
}

fn name_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b':' | b'.' | b'-') || b >= 0x80
}

/// A character XML 1.0 allows in a document.
fn in_character_range(c: char) -> bool {
    matches!(c as u32, 0x09 | 0x0A | 0x0D | 0x20..=0xD7FF | 0xE000..=0xFFFD | 0x10000..=0x10FFFF)
}

/// The local part of a name (`nsname` of encoding/xml).
fn local(name: &str) -> &str {
    match name.split_once(':') {
        Some((space, local)) if !space.is_empty() && !local.is_empty() && !local.contains(':') => {
            local
        }
        _ => name,
    }
}

/// What stopped the reading: the end of the text or something that is not XML (`Err(None)`), or an
/// encoding this tool does not read (`Err(Some(label))`).
type Stop = Option<String>;

impl Reader {
    fn peek(&self) -> Option<u8> {
        self.b.get(self.i).copied()
    }
    fn starts(&self, s: &[u8]) -> bool {
        self.b[self.i..].starts_with(s)
    }
    fn space(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\r' | b'\n' | b'\t')) {
            self.i += 1;
        }
    }
    fn name(&mut self) -> Result<String, Stop> {
        let s = self.i;
        while self.peek().is_some_and(name_byte) {
            self.i += 1;
        }
        let n = std::str::from_utf8(&self.b[s..self.i]).map_err(|_| None)?;
        if !is_name(n) || n.matches(':').count() > 1 {
            return Err(None);
        }
        Ok(n.to_string())
    }
    /// The bytes up to `end`, which is skipped.
    fn until(&mut self, end: &[u8]) -> Result<&[u8], Stop> {
        let s = self.i;
        let at = self.b[s..]
            .windows(end.len())
            .position(|w| w == end)
            .ok_or(None)?;
        self.i = s + at + end.len();
        Ok(&self.b[s..s + at])
    }
    /// Text up to `<` (or up to the quote of an attribute value): entities resolved, line breaks made
    /// `\n`, and only characters XML allows.
    fn text(&mut self, quote: Option<u8>) -> Result<String, Stop> {
        let mut out: Vec<u8> = Vec::new();
        loop {
            let Some(b) = self.peek() else {
                if quote.is_some() {
                    return Err(None);
                }
                break;
            };
            if quote == Some(b) || (quote.is_none() && b == b'<') {
                break;
            }
            if (quote.is_none() && self.starts(b"]]>")) || b == b'<' {
                // "]]>" in text, "<" in a quoted value
                return Err(None);
            }
            self.i += 1;
            match b {
                b'&' => {
                    let ent = self.until(b";")?;
                    let ent = std::str::from_utf8(ent).map_err(|_| None)?;
                    let c = match ent {
                        "lt" => '<',
                        "gt" => '>',
                        "amp" => '&',
                        "apos" => '\'',
                        "quot" => '"',
                        _ => {
                            let n = match ent.strip_prefix("#x") {
                                Some(h)
                                    if !h.is_empty()
                                        && h.bytes().all(|b| b.is_ascii_hexdigit()) =>
                                {
                                    u64::from_str_radix(h, 16)
                                }
                                Some(_) => return Err(None),
                                None => match ent.strip_prefix('#') {
                                    Some(d)
                                        if !d.is_empty()
                                            && d.bytes().all(|b| b.is_ascii_digit()) =>
                                    {
                                        d.parse()
                                    }
                                    _ => return Err(None),
                                },
                            };
                            match n {
                                Ok(n) if n <= 0x10FFFF => {
                                    char::from_u32(n as u32).unwrap_or('\u{FFFD}')
                                }
                                _ => return Err(None),
                            }
                        }
                    };
                    out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
                }
                b'\r' => {
                    if self.peek() == Some(b'\n') {
                        self.i += 1;
                    }
                    out.push(b'\n');
                }
                _ => out.push(b),
            }
        }
        let s = String::from_utf8(out).map_err(|_| None)?;
        if s.chars().all(in_character_range) {
            Ok(s)
        } else {
            Err(None)
        }
    }

    fn token(&mut self) -> Result<Token, Stop> {
        if self.peek().ok_or(None)? != b'<' {
            return Ok(Token::Text(self.text(None)?));
        }
        self.i += 1;
        match self.peek().ok_or(None)? {
            b'/' => {
                self.i += 1;
                let name = self.name()?;
                self.space();
                if self.peek() != Some(b'>') {
                    return Err(None);
                }
                self.i += 1;
                if self.open.pop().as_deref() != Some(name.as_str()) {
                    return Err(None);
                }
                Ok(Token::End)
            }
            b'?' => {
                self.i += 1;
                let target = self.name()?;
                self.space();
                let content = self.until(b"?>")?.to_vec();
                if target == "xml" {
                    let version = proc_inst("version", &content);
                    if !version.is_empty() && version != b"1.0" {
                        return Err(None);
                    }
                    let encoding = proc_inst("encoding", &content);
                    if !encoding.is_empty() && !encoding.eq_ignore_ascii_case(b"utf-8") {
                        let encoding = String::from_utf8_lossy(&encoding).into_owned();
                        let label = encoding
                            .trim_matches([' ', '\t', '\n', '\r', '\x0c'])
                            .to_ascii_lowercase();
                        if !WINDOWS_1252.contains(&label.as_str()) {
                            return Err(Some(encoding));
                        }
                        // the rest of the text is in that encoding
                        let rest: String = self.b[self.i..]
                            .iter()
                            .map(|&b| match b {
                                0x80..=0x9F => {
                                    char::from_u32(HIGH_1252[(b - 0x80) as usize]).unwrap()
                                }
                                _ => b as char,
                            })
                            .collect();
                        self.b.truncate(self.i);
                        self.b.extend_from_slice(rest.as_bytes());
                    }
                }
                Ok(Token::Other)
            }
            b'!' => {
                self.i += 1;
                if self.peek() == Some(b'-') {
                    if !self.starts(b"--") {
                        return Err(None);
                    }
                    self.i += 2;
                    // "--" inside a comment is not XML
                    let s = self.i;
                    let at = self.b[s..]
                        .windows(2)
                        .position(|w| w == b"--")
                        .ok_or(None)?;
                    self.i = s + at + 2;
                    if self.peek() != Some(b'>') {
                        return Err(None);
                    }
                    self.i += 1;
                    return Ok(Token::Other);
                }
                if self.peek() == Some(b'[') {
                    if !self.starts(b"[CDATA[") {
                        return Err(None);
                    }
                    self.i += 7;
                    let raw = self.until(b"]]>")?.to_vec();
                    let s = String::from_utf8(raw)
                        .map_err(|_| None)?
                        .replace("\r\n", "\n")
                        .replace('\r', "\n");
                    return if s.chars().all(in_character_range) {
                        Ok(Token::Text(s))
                    } else {
                        Err(None)
                    };
                }
                // a directive: up to its `>`, past quoted text, nested `<...>` and comments; its first
                // byte is not looked at
                self.peek().ok_or(None)?;
                self.i += 1;
                let (mut depth, mut quote) = (0, None);
                loop {
                    let b = self.peek().ok_or(None)?;
                    self.i += 1;
                    match quote {
                        Some(q) if b == q => quote = None,
                        Some(_) => {}
                        None if b == b'\'' || b == b'"' => quote = Some(b),
                        None if b == b'>' && depth == 0 => break,
                        None if b == b'>' => depth -= 1,
                        None if b == b'<' && self.starts(b"!--") => {
                            self.i += 3;
                            self.until(b"-->")?;
                        }
                        None if b == b'<' => depth += 1,
                        None => {}
                    }
                }
                Ok(Token::Other)
            }
            _ => {
                let name = self.name()?;
                let mut attrs = Vec::new();
                loop {
                    self.space();
                    match self.peek().ok_or(None)? {
                        b'/' => {
                            self.i += 1;
                            if self.peek() != Some(b'>') {
                                return Err(None);
                            }
                            self.i += 1;
                            return Ok(Token::Start(local(&name).to_string(), attrs, true));
                        }
                        b'>' => {
                            self.i += 1;
                            self.open.push(name.clone());
                            return Ok(Token::Start(local(&name).to_string(), attrs, false));
                        }
                        _ => {
                            let attr = self.name()?;
                            self.space();
                            if self.peek() != Some(b'=') {
                                return Err(None);
                            }
                            self.i += 1;
                            self.space();
                            let q = self
                                .peek()
                                .filter(|b| matches!(b, b'"' | b'\''))
                                .ok_or(None)?;
                            self.i += 1;
                            let value = self.text(Some(q))?;
                            self.i += 1;
                            attrs.push((local(&attr).to_string(), value));
                        }
                    }
                }
            }
        }
    }
}

/// `trimNonGraphic`: the text from its first to its last character that Go's `unicode.IsGraphic` holds
/// and `unicode.IsSpace` does not: a letter, mark, number, punctuation or symbol.
fn trim_non_graphic(s: &str) -> String {
    static GRAPHIC: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"[\p{L}\p{M}\p{N}\p{P}\p{S}](?s:.*[\p{L}\p{M}\p{N}\p{P}\p{S}])?")
            .unwrap()
    });
    GRAPHIC
        .find(s)
        .map(|m| m.as_str().to_string())
        .unwrap_or_default()
}

/// `xj.Decoder.Decode`: the tree of what could be read, and the encoding the reading stopped at when
/// it stopped at an `encoding=` this tool does not read.
pub fn decode(xml: &[u8]) -> (Node, Option<String>) {
    let mut r = Reader {
        b: xml.to_vec(),
        i: 0,
        open: Vec::new(),
    };
    // the element being read and the name it goes under; the first is the root, which has no name
    let mut stack: Vec<(String, Node)> = vec![(String::new(), Node::default())];
    let close = |stack: &mut Vec<(String, Node)>| {
        if stack.len() > 1 {
            let (label, n) = stack.pop().unwrap();
            stack.last_mut().unwrap().1.add_child(&label, n);
        }
    };
    let not_read = loop {
        match r.token() {
            Err(stop) => break stop,
            Ok(Token::Other) => {}
            Ok(Token::Text(t)) => stack.last_mut().unwrap().1.data = trim_non_graphic(&t),
            Ok(Token::End) => close(&mut stack),
            Ok(Token::Start(name, attrs, empty)) => {
                let mut n = Node::default();
                for (k, v) in attrs {
                    n.add_child(
                        &format!("-{k}"),
                        Node {
                            data: v,
                            ..Default::default()
                        },
                    );
                }
                stack.push((name, n));
                if empty {
                    close(&mut stack);
                }
            }
        }
    };
    (stack.swap_remove(0).1, not_read)
}

// ---- the JSON writer ---------------------------------------------------------------------------------

/// `sanitiseString`: a JSON string, with `<`, `>` and `&` written as `\u00..`.
fn sanitise(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '\\' | '"' => {
                out.push('\\');
                out.push(c);
            }
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{2028}' => out.push_str("\\u2028"),
            '\u{2029}' => out.push_str("\\u2029"),
            c if (c as u32) < 0x20 || matches!(c, '<' | '>' | '&') => {
                out.push_str(&format!("\\u{:04x}", c as u32))
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// `Encoder.format`, in the layout `json.Indent(.., "", "\t")` gives it.
fn format(n: &Node, level: usize, out: &mut String) {
    if n.children.is_empty() {
        return sanitise(&n.data, out);
    }
    let indent = |out: &mut String, level: usize| {
        out.push('\n');
        out.push_str(&"\t".repeat(level));
    };
    out.push('{');
    let mut first = true;
    let mut member = |out: &mut String, name: &str| {
        if !std::mem::take(&mut first) {
            out.push(',');
        }
        indent(out, level + 1);
        out.push('"');
        out.push_str(name);
        out.push_str("\": ");
    };
    if !n.data.is_empty() {
        member(out, "#content");
        sanitise(&n.data, out);
    }
    for (name, list) in &n.children {
        member(out, name);
        if list.len() > 1 {
            out.push('[');
            for (j, c) in list.iter().enumerate() {
                if j > 0 {
                    out.push(',');
                }
                indent(out, level + 2);
                format(c, level + 2, out);
            }
            indent(out, level + 1);
            out.push(']');
        } else {
            format(&list[0], level + 1, out);
        }
    }
    indent(out, level);
    out.push('}');
}

pub struct Converted {
    pub json: String,
    /// `<world>` has a `<locked>`: the Go prints "Locked!"
    pub locked: bool,
}

/// main.go: the text of `eqemu_config.json` for the text of `eqemu_config.xml`.
pub fn convert(xml: &[u8]) -> Result<Converted, String> {
    // "detect malformed xml in eqemuconfig": the first line of the old template has no `?` at its end
    let from = b"<?xml version=\"1.0\">";
    let mut text = xml.to_vec();
    if let Some(at) = text.windows(from.len()).position(|w| w == from) {
        text.splice(
            at..at + from.len(),
            b"<?xml version=\"1.0\"?>".iter().copied(),
        );
    }
    // Go's string(data): what is not UTF-8 would stop the XML reader where it stands, as it does here
    let (mut root, not_read) = decode(&text);
    let Some(server) = root.get_mut("server").and_then(|l| l.first_mut()) else {
        return Err(match not_read {
            Some(e) => format!(
                "Failed to decode eqemu_config.xml: encoding {e:?} is not one this tool reads"
            ),
            None => "Server element not found".into(),
        });
    };
    // locked: "true" is only way to trigger locked
    let mut locked = false;
    if let Some(l) = server
        .get_mut("world")
        .and_then(|l| l.first_mut())
        .and_then(|world| world.get_mut("locked"))
        .and_then(|l| l.first_mut())
    {
        locked = true;
        l.data = "true".into();
    }
    for element in [
        "chatserver",
        "directories",
        "files",
        "launcher",
        "mailserver",
        "webinterface",
        "world",
        "zones",
    ] {
        if server
            .get(element)
            .is_some_and(|l| l[0].children.is_empty())
        {
            server.children.retain(|(n, _)| n != element);
        }
    }
    let mut json = String::new();
    format(&root, 0, &mut json);
    json.push('\n');
    // json.Indent refuses what is not JSON: a member name is written as it is
    if serde_json::from_str::<serde_json::Value>(&json).is_err() {
        return Err("Failed to encode json: a name of the XML cannot be a JSON member name".into());
    }
    Ok(Converted { json, locked })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elements_attributes_text_and_arrays() {
        let x = b"<?xml version=\"1.0\">\n<server>\n\t<world>\n\t\t<shortname> my &amp; server </shortname>\n\t\t<locked/>\n\
            \t\t<http port=\"9080\" enabled='false'/>\n\t\t<!-- a comment -->\n\t</world>\n\t<zones>\n\t\t<ports low=\"7000\" high=\"7100\"/>\n\t</zones>\n\
            \t<mailserver/>\n\t<chatserver>text only</chatserver>\n\t<a>1</a><a>2</a>\n</server>\n";
        let c = convert(x).unwrap();
        assert!(c.locked);
        assert_eq!(
            c.json,
            "{\n\t\"server\": {\n\t\t\"world\": {\n\t\t\t\"shortname\": \"my \\u0026 server\",\n\t\t\t\"locked\": \"true\",\n\
             \t\t\t\"http\": {\n\t\t\t\t\"-port\": \"9080\",\n\t\t\t\t\"-enabled\": \"false\"\n\t\t\t}\n\t\t},\n\
             \t\t\"zones\": {\n\t\t\t\"ports\": {\n\t\t\t\t\"-low\": \"7000\",\n\t\t\t\t\"-high\": \"7100\"\n\t\t\t}\n\t\t},\n\
             \t\t\"a\": [\n\t\t\t\"1\",\n\t\t\t\"2\"\n\t\t]\n\t}\n}\n"
        );
    }

    #[test]
    fn what_is_not_xml_ends_the_reading() {
        assert_eq!(
            convert(b"<server><world>").err().unwrap(),
            "Server element not found"
        );
        assert_eq!(
            convert(b"<server><a>x</b></server>").err().unwrap(),
            "Server element not found"
        );
        assert_eq!(
            convert(b"<server><!-- a -- b --></server>").err().unwrap(),
            "Server element not found"
        );
        assert_eq!(
            convert(b"<server a=1/>").err().unwrap(),
            "Server element not found"
        );
        // after the end of <server> it is too late to matter
        assert_eq!(
            convert(b"<server><a>x</a></server><oops").unwrap().json,
            "{\n\t\"server\": {\n\t\t\"a\": \"x\"\n\t}\n}\n"
        );
        assert!(
            convert(b"<?xml version=\"1.0\" encoding=\"koi8-r\"?><server/>")
                .err()
                .unwrap()
                .contains("koi8-r")
        );
    }

    #[test]
    fn text_is_trimmed_and_the_last_piece_counts() {
        let n = decode("<a>\u{feff} x y \u{a0}</a><b>one<c/>two</b><d>one<c/> </d>".as_bytes()).0;
        assert_eq!(n.get("a").unwrap()[0].data, "x y");
        assert_eq!(n.get("b").unwrap()[0].data, "two");
        assert_eq!(n.get("d").unwrap()[0].data, "");
        let n = decode(b"<?xml version='1.0' encoding='ISO-8859-1'?><a n:b='\xe9'>\x80</a>").0;
        assert_eq!(n.get("a").unwrap()[0].data, "\u{20ac}");
        assert_eq!(n.get("a").unwrap()[0].get("-b").unwrap()[0].data, "\u{e9}");
    }
}
