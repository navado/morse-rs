//! Code tables as plugins: ITU Latin and its national extensions,
//! Cyrillic, Greek, Hebrew, Arabic, Persian, Wabun, SKATS, American Morse
//! and the Chinese telegraph code (a codebook over ITU digits).
//!
//! A `CodeTable` maps code groups to text and back. Text is normalised per
//! table before encoding (upper case, final forms, accents a table does not
//! have), and decoded text is composed per table (Wabun dakuten, Hangul
//! syllables, Chinese telegraph groups).

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::table::{itu_code, prosign_code, ITU_CHARS};
use crate::tables::*;
use crate::types::{CoreError, Element};

/// How a table's text is formed from its code groups.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TableKind {
    /// One code group per character.
    Plain,
    /// Japanese kana: dakuten / handakuten are separate groups.
    Wabun,
    /// Korean jamo composed into Hangul syllables.
    Skats,
    /// American (railroad) Morse: its own codes and timing (`american`).
    American,
    /// Four-digit groups mapped to Hanzi (Chinese telegraph code).
    Codebook,
}

impl TableKind {
    pub fn as_u8(self) -> u8 {
        self as u8
    }
    pub fn from_u8(v: u8) -> Option<Self> {
        [Self::Plain, Self::Wabun, Self::Skats, Self::American, Self::Codebook].get(v as usize).copied()
    }
}

/// A table as compiled into the library.
#[derive(Debug, Clone, Copy)]
pub struct TableDef {
    /// Short id, e.g. `"cyrillic-ru"`.
    pub id: &'static str,
    pub name: &'static str,
    /// Unicode script of the letters.
    pub script: &'static str,
    pub kind: TableKind,
    /// National letters (on top of ITU Latin when `latin`).
    pub entries: &'static [(&'static str, &'static str)],
    /// Include ITU Latin letters (Latin extensions).
    pub latin: bool,
    /// Include ITU digits and punctuation whose codes are free.
    pub itu_extras: bool,
}

const fn def(id: &'static str, name: &'static str, script: &'static str, kind: TableKind, entries: &'static [(&'static str, &'static str)], latin: bool) -> TableDef {
    TableDef { id, name, script, kind, entries, latin, itu_extras: true }
}

/// Every built-in table.
pub const TABLES: &[TableDef] = &[
    def("itu", "ITU Latin (ITU-R M.1677-1)", "Latin", TableKind::Plain, &[], true),
    def("latin-de", "German (Ä Ö Ü ß CH)", "Latin", TableKind::Plain, LATIN_DE, true),
    def("latin-pl", "Polish", "Latin", TableKind::Plain, LATIN_PL, true),
    def("latin-es", "Spanish (Ñ CH)", "Latin", TableKind::Plain, LATIN_ES, true),
    def("latin-sv", "Swedish / Finnish (Å Ä Ö)", "Latin", TableKind::Plain, LATIN_SV, true),
    def("latin-no", "Norwegian / Danish (Æ Ø Å)", "Latin", TableKind::Plain, LATIN_NO, true),
    def("cyrillic-ru", "Russian Cyrillic", "Cyrillic", TableKind::Plain, CYRILLIC_RU, false),
    def("cyrillic-uk", "Ukrainian Cyrillic", "Cyrillic", TableKind::Plain, CYRILLIC_UK, false),
    def("cyrillic-bg", "Bulgarian Cyrillic", "Cyrillic", TableKind::Plain, CYRILLIC_BG, false),
    def("greek", "Greek", "Greek", TableKind::Plain, GREEK, false),
    def("hebrew", "Hebrew", "Hebrew", TableKind::Plain, HEBREW, false),
    def("arabic", "Arabic", "Arabic", TableKind::Plain, ARABIC, false),
    def("persian", "Persian", "Arabic", TableKind::Plain, PERSIAN, false),
    def("wabun", "Japanese Wabun (kana)", "Katakana", TableKind::Wabun, WABUN, false),
    def("skats", "Korean SKATS (jamo)", "Hangul", TableKind::Skats, SKATS, false),
    def("american", "American (railroad) Morse", "Latin", TableKind::American, &[], false),
    def("ctc", "Chinese telegraph code (4-digit groups)", "Han", TableKind::Codebook, &[], false),
];

/// A built-in table by id.
pub fn table_def(id: &str) -> Option<&'static TableDef> {
    TABLES.iter().find(|t| t.id == id)
}

/// A code table: code groups to text and back.
#[derive(Debug, Clone, PartialEq)]
pub struct CodeTable {
    pub id: String,
    pub kind: TableKind,
    entries: Vec<(String, String)>,
    by_code: HashMap<String, usize>,
    by_text: HashMap<String, usize>,
}

impl CodeTable {
    /// A table from `(code, text)` pairs. Codes must be unique.
    pub fn new(id: &str, kind: TableKind, entries: Vec<(String, String)>) -> Result<Self, CoreError> {
        let mut by_code = HashMap::new();
        let mut by_text = HashMap::new();
        for (i, (code, text)) in entries.iter().enumerate() {
            let ok = !code.is_empty() && code.chars().all(|c| matches!(c, '.' | '-' | 'L' | '0' | ' '));
            if !ok || by_code.insert(code.clone(), i).is_some() {
                return Err(CoreError::InvalidTable(format!("{id}: bad or duplicate code {code:?} ({text})")));
            }
            by_text.entry(text.clone()).or_insert(i);
        }
        Ok(Self { id: id.to_string(), kind, entries, by_code, by_text })
    }

    /// The built-in table with this id.
    pub fn builtin(id: &str) -> Option<Self> {
        table_def(id).map(Self::from_def)
    }

    /// Expand a built-in definition: national letters, then ITU Latin
    /// letters (extensions), then ITU digits and punctuation whose codes
    /// no letter of the table uses.
    pub fn from_def(d: &TableDef) -> Self {
        if d.kind == TableKind::American {
            let e = crate::american::AMERICAN.iter().map(|(t, c)| (c.to_string(), t.to_string())).collect();
            return Self::new(d.id, d.kind, e).expect("valid American table");
        }
        let mut e: Vec<(String, String)> = d.entries.iter().map(|(c, t)| (c.to_string(), t.to_string())).collect();
        let add = |e: &mut Vec<(String, String)>, ch: char| {
            let code = itu_code(ch).expect("ITU char");
            if !e.iter().any(|(c, _)| c == code) {
                e.push((code.to_string(), ch.to_string()));
            }
        };
        if d.latin {
            ('A'..='Z').for_each(|c| add(&mut e, c));
        }
        if d.itu_extras {
            let only_digits = d.kind == TableKind::Codebook;
            ITU_CHARS.chars().filter(|c| !c.is_ascii_alphabetic() && (!only_digits || c.is_ascii_digit())).for_each(|c| add(&mut e, c));
        }
        Self::new(d.id, d.kind, e).expect("built-in tables have unique codes")
    }

    pub fn entries(&self) -> &[(String, String)] {
        &self.entries
    }

    /// Text of a code group: a table entry, else an ITU prosign (`<SK>`).
    pub fn decode(&self, code: &str) -> Option<String> {
        if let Some(&i) = self.by_code.get(code) {
            return Some(self.entries[i].1.clone());
        }
        crate::table::PROSIGNS.iter().find(|p| prosign_code(p) == Some(code)).map(|p| format!("<{p}>"))
    }

    /// Text of a code group, entries only.
    pub fn get(&self, code: &str) -> Option<&str> {
        self.by_code.get(code).map(|&i| self.entries[i].1.as_str())
    }

    /// Code of a table text.
    pub fn code_of(&self, text: &str) -> Option<&str> {
        self.by_text.get(text).map(|&i| self.entries[i].0.as_str())
    }

    /// Text in the table's units: upper case, letters the table lacks
    /// mapped to the ones it has (Ё → Е, final forms, accents, small kana),
    /// Hangul syllables split into jamo, dakuten split from kana.
    pub fn normalize(&self, text: &str) -> String {
        let mut out = String::with_capacity(text.len());
        for ch in text.chars() {
            self.normalize_char(ch, &mut out);
        }
        out
    }

    fn normalize_char(&self, ch: char, out: &mut String) {
        if self.kind == TableKind::Skats && crate::hangul::decompose_into(ch, out) {
            return;
        }
        if self.kind == TableKind::Wabun && wabun_split(ch, out) {
            return;
        }
        let s: String = ch.to_string();
        if self.by_text.contains_key(&s) {
            out.push(ch);
            return;
        }
        let up: String = ch.to_uppercase().collect();
        if up != s && up.chars().count() == 1 {
            let u = up.chars().next().expect("one char");
            return self.normalize_char(u, out);
        }
        if let Some(m) = alias(ch) {
            if m.chars().all(|c| self.by_text.contains_key(&c.to_string())) {
                out.push_str(m);
                return;
            }
        }
        if ch == 'ß' {
            out.push_str("SS");
            return;
        }
        out.push(ch);
    }

    /// Units of normalised text for encoding and for language models: one
    /// table entry (single character), a space, a prosign (`<..>`), or a
    /// character without a code (`None`).
    pub fn units(&self, text: &str) -> Vec<Unit> {
        let norm = self.normalize(text);
        let mut out = Vec::new();
        let mut it = norm.chars().peekable();
        while let Some(c) = it.next() {
            if c.is_whitespace() {
                if !matches!(out.last(), Some(Unit::Space) | None) {
                    out.push(Unit::Space);
                }
                continue;
            }
            if c == '<' {
                let name: String = it.by_ref().take_while(|&x| x != '>').collect();
                out.push(Unit::Prosign(name));
                continue;
            }
            let s = c.to_string();
            match self.by_text.get(&s) {
                Some(&i) => out.push(Unit::Char(i)),
                None => out.push(Unit::Missing(c)),
            }
        }
        out
    }

    /// Text of a sequence of decoded groups, composed for display:
    /// Wabun dakuten joined to their kana, SKATS jamo to Hangul syllables
    /// (`syllables`: log-frequency of syllables, to choose between
    /// readings such as 악가 / 아까), Chinese telegraph groups to Hanzi.
    pub fn compose(&self, text: &str, syllables: Option<&HashMap<char, f32>>, codebook: Option<&Codebook>) -> String {
        match self.kind {
            TableKind::Wabun => wabun_compose(text),
            TableKind::Skats => crate::hangul::compose(text, syllables),
            TableKind::Codebook => codebook.map_or_else(|| text.to_string(), |cb| cb.compose(text)),
            _ => text.to_string(),
        }
    }
}

/// One unit of text in a table (see `CodeTable::units`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unit {
    Char(usize),
    Space,
    Prosign(String),
    Missing(char),
}

/// Letters some tables do not have, mapped to ones they do.
fn alias(c: char) -> Option<&'static str> {
    Some(match c {
        // Cyrillic
        'Ё' | 'ё' => "Е",
        'Ґ' | 'ґ' => "Г",
        // Greek: accents and final sigma
        'ά' | 'Ά' => "Α",
        'έ' | 'Έ' => "Ε",
        'ή' | 'Ή' => "Η",
        'ί' | 'Ί' | 'ϊ' | 'ΐ' | 'Ϊ' => "Ι",
        'ό' | 'Ό' => "Ο",
        'ύ' | 'Ύ' | 'ϋ' | 'ΰ' | 'Ϋ' => "Υ",
        'ώ' | 'Ώ' => "Ω",
        'ς' => "Σ",
        // Hebrew final forms
        'ך' => "כ",
        'ם' => "מ",
        'ן' => "נ",
        'ף' => "פ",
        'ץ' => "צ",
        // Arabic and Persian letter variants
        'أ' | 'إ' | 'آ' | 'ٱ' => "ا",
        'ة' => "ه",
        'ى' => "ي",
        'ئ' | 'ؤ' => "ء",
        'ي' => "ی",
        'ك' => "ک",
        'ی' => "ي",
        'ک' => "ك",
        'ۀ' => "ه",
        // Latin accents
        'À' | 'Á' | 'Â' | 'Ã' | 'à' | 'á' | 'â' | 'ã' => "A",
        'È' | 'É' | 'Ê' | 'Ë' | 'è' | 'é' | 'ê' | 'ë' => "E",
        'Ì' | 'Í' | 'Î' | 'Ï' | 'ì' | 'í' | 'î' | 'ï' => "I",
        'Ò' | 'Ó' | 'Ô' | 'Õ' | 'ò' | 'ó' | 'ô' | 'õ' => "O",
        'Ù' | 'Ú' | 'Û' | 'ù' | 'ú' | 'û' => "U",
        'Ü' | 'ü' => "U",
        'Ö' | 'ö' => "O",
        'Ä' | 'ä' => "A",
        'Ç' | 'ç' => "C",
        'Ñ' | 'ñ' => "N",
        // Wabun: hiragana and small kana are handled in `wabun_split`
        _ => return None,
    })
}

/// Wabun units of a kana: hiragana to katakana, small kana to full size,
/// voiced kana split into kana + dakuten (゛) or handakuten (゜). False
/// when `c` needs nothing of this.
fn wabun_split(c: char, out: &mut String) -> bool {
    let c = match c as u32 {
        0x3041..=0x3096 => char::from_u32(c as u32 + 0x60).expect("katakana"),
        _ => c,
    };
    for (i, row) in VOICED.iter().enumerate() {
        if let Some(p) = row.chars().position(|x| x == c) {
            out.push(BASE[i].chars().nth(p).expect("base kana"));
            out.push(if i == 1 { '゜' } else { '゛' });
            return true;
        }
    }
    let full = match c {
        'ァ' => "ア",
        'ィ' => "イ",
        'ゥ' => "ウ",
        'ェ' => "エ",
        'ォ' => "オ",
        'ッ' => "ツ",
        'ャ' => "ヤ",
        'ュ' => "ユ",
        'ョ' => "ヨ",
        'ヮ' => "ワ",
        'ヵ' => "カ",
        'ヶ' => "ケ",
        'ヴ' => "ウ゛",
        '・' | '\u{3000}' => " ",
        '。' => "、",
        '\u{3099}' | '\u{309B}' => "゛",
        '\u{309A}' | '\u{309C}' => "゜",
        _ => {
            if (c as u32) >= 0x30A1 && (c as u32) <= 0x30FA {
                out.push(c);
                return true;
            }
            return false;
        }
    };
    out.push_str(full);
    true
}

/// Voiced kana (row 0: dakuten, row 1: handakuten) and their bases.
const VOICED: [&str; 2] = ["ガギグゲゴザジズゼゾダヂヅデドバビブベボ", "パピプペポ"];
const BASE: [&str; 2] = ["カキクケコサシスセソタチツテトハヒフヘホ", "ハヒフヘホ"];

/// Join dakuten / handakuten with the kana before them (カ゛ → ガ).
pub fn wabun_compose(text: &str) -> String {
    let mut out: Vec<char> = Vec::with_capacity(text.len());
    for c in text.chars() {
        let row = match c {
            '゛' => 0,
            '゜' => 1,
            _ => {
                out.push(c);
                continue;
            }
        };
        let joined = out.last().and_then(|&b| BASE[row].chars().position(|x| x == b)).and_then(|p| VOICED[row].chars().nth(p));
        match (joined, out.last().copied()) {
            (Some(v), _) => *out.last_mut().expect("last") = v,
            (None, Some('ウ')) if row == 0 => *out.last_mut().expect("last") = 'ヴ',
            _ => out.push(c),
        }
    }
    out.into_iter().collect()
}

/// Chinese telegraph code: four-digit groups to Hanzi (mainland codes).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Codebook {
    to_char: HashMap<u16, char>,
    to_code: HashMap<char, u16>,
}

impl Codebook {
    /// From `(code, hanzi)` pairs; the first code of a character is the
    /// one it encodes to.
    pub fn new(pairs: impl IntoIterator<Item = (u16, char)>) -> Self {
        let mut cb = Self::default();
        for (code, c) in pairs {
            cb.to_char.entry(code).or_insert(c);
            cb.to_code.entry(c).or_insert(code);
        }
        cb
    }
    pub fn len(&self) -> usize {
        self.to_char.len()
    }
    pub fn is_empty(&self) -> bool {
        self.to_char.is_empty()
    }
    pub fn hanzi(&self, code: u16) -> Option<char> {
        self.to_char.get(&code).copied()
    }
    pub fn code(&self, c: char) -> Option<u16> {
        self.to_code.get(&c).copied()
    }
    /// Pairs sorted by code.
    pub fn pairs(&self) -> Vec<(u16, char)> {
        let mut v: Vec<(u16, char)> = self.to_char.iter().map(|(&k, &v)| (k, v)).collect();
        v.sort();
        v
    }
    /// Hanzi as space-separated four-digit groups ("中国" → "0022 0948").
    /// Characters without a code are dropped.
    pub fn to_digits(&self, text: &str) -> String {
        text.chars().filter_map(|c| self.code(c)).map(|k| format!("{k:04}")).collect::<Vec<_>>().join(" ")
    }
    /// Four-digit groups to Hanzi; other words are kept as they are.
    pub fn compose(&self, text: &str) -> String {
        let mut out = String::new();
        let mut prev_han = false;
        for w in text.split(' ').filter(|w| !w.is_empty()) {
            let han = (w.len() == 4 && w.bytes().all(|b| b.is_ascii_digit())).then(|| w.parse::<u16>().ok()).flatten().and_then(|k| self.hanzi(k));
            match han {
                Some(c) => {
                    out.push(c);
                    prev_han = true;
                }
                None => {
                    if !out.is_empty() && (!prev_han || !out.ends_with(' ')) {
                        out.push(' ');
                    }
                    out.push_str(w);
                    out.push(' ');
                    prev_han = false;
                }
            }
        }
        out.trim_end().to_string()
    }
}

/// Encode text with a table (any kind but American; see
/// `american::american_timeline`). As `encode`: runs of whitespace are one
/// word gap, `<XX>` is a prosign; a Codebook table encodes Hanzi as their
/// four-digit groups (`codebook` required).
pub fn encode_with(text: &str, table: &CodeTable, codebook: Option<&Codebook>, skip_unsupported: bool) -> Result<Vec<Element>, CoreError> {
    if table.kind == TableKind::American {
        return Err(CoreError::InvalidTable("American Morse has its own timing: use american_timeline".into()));
    }
    let digits;
    let text = match (table.kind, codebook) {
        (TableKind::Codebook, Some(cb)) => {
            digits = text.split_whitespace().map(|w| if w.chars().any(|c| cb.code(c).is_some()) { cb.to_digits(w) } else { w.to_string() }).collect::<Vec<_>>().join(" ");
            digits.as_str()
        }
        _ => text,
    };
    let mut codes: Vec<Option<String>> = Vec::new();
    for u in table.units(text) {
        match u {
            Unit::Space => codes.push(None),
            Unit::Char(i) => codes.push(Some(table.entries[i].0.clone())),
            Unit::Prosign(p) => codes.push(Some(prosign_code(&p).ok_or(CoreError::UnknownProsign(p))?.to_string())),
            Unit::Missing(_) if skip_unsupported => {}
            Unit::Missing(c) => return Err(CoreError::UnsupportedChar(c)),
        }
    }
    while codes.first().is_some_and(|c| c.is_none()) {
        codes.remove(0);
    }
    if !codes.iter().any(|c| c.is_some()) {
        return Err(CoreError::Empty);
    }
    let mut out = Vec::new();
    let mut prev_was_char = false;
    for code in codes {
        match code {
            None => {
                out.push(Element::Gap7);
                prev_was_char = false;
            }
            Some(code) => {
                if prev_was_char {
                    out.push(Element::Gap3);
                }
                for (i, s) in code.chars().enumerate() {
                    if i > 0 {
                        out.push(Element::Gap1);
                    }
                    out.push(if s == '.' { Element::Dit } else { Element::Dah });
                }
                prev_was_char = true;
            }
        }
    }
    Ok(out)
}
