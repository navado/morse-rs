//! Code packs: operating codes (Q codes, CW abbreviations, prosigns,
//! contest exchanges, call signs, Z codes, national equivalents) as whole
//! tokens. A code pack is layered over any language pack: the beam search
//! adds a bonus when a word reads as a complete code token or matches one
//! of the pack's patterns (call sign, contest number), and the output lists
//! the recognised tokens with their meaning (`TokenInfo`).
//!
//! The text itself is never rewritten: cut numbers (`5NN`, `A4`) stay as
//! sent; their digit value goes in `TokenInfo::value`.
//!
//! Sources are TOML files in `packs/src/`, built by `build-codes`
//! (morse-eval) into the `MCP1` format below. The built packs are compiled
//! into the library (`assets/codes/`), so they need no loading.
//!
//! Format `MCP1` (little endian; strings are u16 length + UTF-8):
//!
//! ```text
//! magic "MCP1", u16 version
//! str id, str name, str locale, str alphabet, str notes
//! u32 tokens, tokens x (str text, str kind, str meaning, u8 boost in tenths)
//! u16 patterns, patterns x (str name, str kind, str meaning, str expr, u8 flags, u8 boost)
//! u32 prefixes, prefixes x (str from, str to, str country)
//! ```
//!
//! Pattern syntax: a sequence of atoms, each a literal character or a class
//! `[A-Z0-9/]`, optionally followed by `{m}`, `{m,n}`, `?`, `+` or `*`
//! (`+` and `*` allow up to 8). Flags: 1 = needs a digit, 2 = call sign
//! (the prefix must be allocated), 4 = cut number (value in digits).

use std::collections::HashMap;
use std::sync::{OnceLock, RwLock};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::lookup::Token;

const MAGIC: &[u8; 4] = b"MCP1";
/// Format version written by this library.
pub const CODE_PACK_VERSION: u16 = 1;
/// Largest code pack accepted (bytes).
pub const MAX_CODE_PACK_BYTES: usize = 300 * 1024;

/// Pattern flag: the word must contain a digit.
pub const PAT_NEED_DIGIT: u8 = 1;
/// Pattern flag: a call sign; its prefix must be in a prefix table.
pub const PAT_CALLSIGN: u8 = 2;
/// Pattern flag: a contest number with cut digits (value = digits).
pub const PAT_CUT: u8 = 4;

/// One code token: `QRZ?`, `TNX`, `<SK>`, `5NN`.
#[derive(Debug, Clone, PartialEq)]
pub struct CodeToken {
    pub text: String,
    /// `q-code`, `q-question`, `abbreviation`, `prosign`, `report`, ...
    pub kind: String,
    /// Meaning in English (the pack's `locale`).
    pub meaning: String,
    /// Bonus multiplier (1.0 = the configured code weight).
    pub boost: f32,
}

/// A token pattern: call signs, contest numbers, grid squares.
#[derive(Debug, Clone, PartialEq)]
pub struct CodePattern {
    pub name: String,
    pub kind: String,
    pub meaning: String,
    pub expr: String,
    pub flags: u8,
    pub boost: f32,
    items: Vec<Item>,
}

/// An ITU call sign series (`"DA"`..`"DR"`), or an amateur prefix when
/// `to` is empty (e.g. `"KH6"`: matched as a plain prefix of the call).
#[derive(Debug, Clone, PartialEq)]
pub struct PrefixRange {
    pub from: String,
    pub to: String,
    pub country: String,
}

#[derive(Debug, Clone, PartialEq)]
struct Item {
    class: Vec<(char, char)>,
    min: u8,
    max: u8,
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum CodePackError {
    #[error("not a code pack (bad magic)")]
    Magic,
    #[error("code pack version {0} is newer than this decoder ({CODE_PACK_VERSION})")]
    Version(u16),
    #[error("code pack is {0} bytes; the limit is {MAX_CODE_PACK_BYTES}")]
    TooLarge(usize),
    #[error("truncated or corrupt code pack")]
    Corrupt,
    #[error("bad pattern {0:?}: {1}")]
    Pattern(String, String),
    #[error("the code pack registry is full ({MAX_CODE_PACKS} packs)")]
    Full,
}

fn parse_expr(expr: &str) -> Result<Vec<Item>, String> {
    let cs: Vec<char> = expr.chars().collect();
    let mut i = 0;
    let mut items: Vec<Item> = vec![];
    while i < cs.len() {
        let class = match cs[i] {
            '[' => {
                let mut cl = vec![];
                i += 1;
                while i < cs.len() && cs[i] != ']' {
                    let a = if cs[i] == '\\' && i + 1 < cs.len() {
                        i += 1;
                        cs[i]
                    } else {
                        cs[i]
                    };
                    if i + 2 < cs.len() && cs[i + 1] == '-' && cs[i + 2] != ']' {
                        cl.push((a, cs[i + 2]));
                        i += 3;
                    } else {
                        cl.push((a, a));
                        i += 1;
                    }
                }
                if i >= cs.len() {
                    return Err("unclosed [".into());
                }
                i += 1;
                cl
            }
            '\\' if i + 1 < cs.len() => {
                i += 2;
                vec![(cs[i - 1], cs[i - 1])]
            }
            c @ ('{' | '}' | '?' | '+' | '*' | ']') => return Err(format!("unexpected {c:?}")),
            c => {
                i += 1;
                vec![(c, c)]
            }
        };
        let (mut min, mut max) = (1u8, 1u8);
        if i < cs.len() {
            match cs[i] {
                '?' => (min, max, i) = (0, 1, i + 1),
                '+' => (min, max, i) = (1, 8, i + 1),
                '*' => (min, max, i) = (0, 8, i + 1),
                '{' => {
                    let end = cs[i..].iter().position(|&c| c == '}').ok_or("unclosed {")? + i;
                    let body: String = cs[i + 1..end].iter().collect();
                    let mut p = body.split(',').map(|x| x.trim().parse::<u8>());
                    let a = p.next().and_then(|r| r.ok()).ok_or("bad {m,n}")?;
                    let b = match p.next() {
                        Some(r) => r.map_err(|_| "bad {m,n}")?,
                        None => a,
                    };
                    if b < a || b == 0 || b > 16 {
                        return Err("bad {m,n}".into());
                    }
                    (min, max, i) = (a, b, end + 1);
                }
                _ => {}
            }
        }
        items.push(Item { class, min, max });
    }
    if items.is_empty() {
        return Err("empty".into());
    }
    if items.iter().map(|it| it.max as usize + 1).sum::<usize>() > 63 {
        return Err("too long (at most 63 positions)".into());
    }
    Ok(items)
}

impl CodePattern {
    pub fn new(name: &str, kind: &str, meaning: &str, expr: &str, flags: u8, boost: f32) -> Result<Self, CodePackError> {
        let items = parse_expr(expr).map_err(|e| CodePackError::Pattern(expr.into(), e))?;
        Ok(CodePattern { name: name.into(), kind: kind.into(), meaning: meaning.into(), expr: expr.into(), flags, boost, items })
    }

    fn offsets(&self) -> Vec<usize> {
        let mut o = vec![];
        let mut n = 0;
        for it in &self.items {
            o.push(n);
            n += it.max as usize + 1;
        }
        o.push(n); // the end position
        o
    }

    fn closure(&self, offs: &[usize], mut set: u64) -> u64 {
        loop {
            let mut next = set;
            for (i, it) in self.items.iter().enumerate() {
                for c in it.min..=it.max {
                    if set >> (offs[i] + c as usize) & 1 == 1 {
                        next |= 1 << offs[i + 1];
                    }
                }
            }
            if next == set {
                return set;
            }
            set = next;
        }
    }

    fn start(&self, offs: &[usize]) -> u64 {
        self.closure(offs, 1)
    }

    fn step(&self, offs: &[usize], set: u64, ch: char) -> u64 {
        let mut next = 0u64;
        for (i, it) in self.items.iter().enumerate() {
            if !it.class.iter().any(|&(a, b)| a <= ch && ch <= b) {
                continue;
            }
            for c in 0..it.max {
                if set >> (offs[i] + c as usize) & 1 == 1 {
                    next |= 1 << (offs[i] + c as usize + 1);
                }
            }
        }
        if next == 0 {
            0
        } else {
            self.closure(offs, next)
        }
    }

    /// Whether the whole word matches the expression (flags not checked).
    pub fn matches_shape(&self, word: &str) -> bool {
        let offs = self.offsets();
        let mut s = self.start(&offs);
        for ch in word.chars() {
            s = self.step(&offs, s, ch);
            if s == 0 {
                return false;
            }
        }
        s >> offs[self.items.len()] & 1 == 1
    }

    fn chars(&self) -> impl Iterator<Item = char> + '_ {
        self.items.iter().flat_map(|it| it.class.iter().flat_map(|&(a, b)| a..=b))
    }
}

/// A code pack.
#[derive(Debug, Clone, PartialEq)]
pub struct CodePack {
    /// Short id used on the command line and in configs, e.g. `"ham-q"`.
    pub id: String,
    pub name: String,
    /// Language of the meanings (BCP 47), `"en"` for now.
    pub locale: String,
    /// Code table the tokens are written in (`"itu"`, `"cyrillic-ru"`).
    pub alphabet: String,
    /// Sources and licences.
    pub notes: String,
    pub tokens: Vec<CodeToken>,
    pub patterns: Vec<CodePattern>,
    pub prefixes: Vec<PrefixRange>,
}

fn put_str(w: &mut Vec<u8>, s: &str) {
    w.extend_from_slice(&(s.len() as u16).to_le_bytes());
    w.extend_from_slice(s.as_bytes());
}

struct Reader<'a> {
    b: &'a [u8],
    i: usize,
}

impl<'a> Reader<'a> {
    fn bytes(&mut self, n: usize) -> Option<&'a [u8]> {
        let s = self.b.get(self.i..self.i.checked_add(n)?)?;
        self.i += n;
        Some(s)
    }
    fn u8(&mut self) -> Option<u8> {
        Some(self.bytes(1)?[0])
    }
    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.bytes(2)?.try_into().ok()?))
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.bytes(4)?.try_into().ok()?))
    }
    fn str(&mut self) -> Option<String> {
        let n = self.u16()? as usize;
        String::from_utf8(self.bytes(n)?.to_vec()).ok()
    }
    /// A count of items of at least `min_bytes` each, `None` when the rest
    /// of the input cannot hold that many.
    fn count(&self, n: usize, min_bytes: usize) -> Option<usize> {
        (n.checked_mul(min_bytes)? <= self.b.len() - self.i).then_some(n)
    }
}

fn boost_byte(b: f32) -> u8 {
    (b * 10.0).round().clamp(0.0, 255.0) as u8
}

impl CodePack {
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut w = MAGIC.to_vec();
        w.extend_from_slice(&CODE_PACK_VERSION.to_le_bytes());
        for s in [&self.id, &self.name, &self.locale, &self.alphabet, &self.notes] {
            put_str(&mut w, s);
        }
        w.extend_from_slice(&(self.tokens.len() as u32).to_le_bytes());
        for t in &self.tokens {
            put_str(&mut w, &t.text);
            put_str(&mut w, &t.kind);
            put_str(&mut w, &t.meaning);
            w.push(boost_byte(t.boost));
        }
        w.extend_from_slice(&(self.patterns.len() as u16).to_le_bytes());
        for p in &self.patterns {
            for s in [&p.name, &p.kind, &p.meaning, &p.expr] {
                put_str(&mut w, s);
            }
            w.push(p.flags);
            w.push(boost_byte(p.boost));
        }
        w.extend_from_slice(&(self.prefixes.len() as u32).to_le_bytes());
        for p in &self.prefixes {
            put_str(&mut w, &p.from);
            put_str(&mut w, &p.to);
            put_str(&mut w, &p.country);
        }
        w
    }

    pub fn from_bytes(b: &[u8]) -> Result<CodePack, CodePackError> {
        if b.len() > MAX_CODE_PACK_BYTES {
            return Err(CodePackError::TooLarge(b.len()));
        }
        if b.len() < 6 || &b[..4] != MAGIC {
            return Err(CodePackError::Magic);
        }
        let mut r = Reader { b, i: 4 };
        let v = r.u16().ok_or(CodePackError::Corrupt)?;
        if v > CODE_PACK_VERSION {
            return Err(CodePackError::Version(v));
        }
        Self::read(&mut r).ok_or(CodePackError::Corrupt)?
    }

    fn read(r: &mut Reader) -> Option<Result<CodePack, CodePackError>> {
        let (id, name, locale, alphabet, notes) = (r.str()?, r.str()?, r.str()?, r.str()?, r.str()?);
        let n = r.u32()? as usize;
        let n = r.count(n, 7)?;
        let mut tokens = Vec::with_capacity(n);
        for _ in 0..n {
            tokens.push(CodeToken { text: r.str()?, kind: r.str()?, meaning: r.str()?, boost: r.u8()? as f32 / 10.0 });
        }
        let np = r.u16()? as usize;
        let np = r.count(np, 10)?;
        let mut patterns = vec![];
        for _ in 0..np {
            let (pn, k, m, e) = (r.str()?, r.str()?, r.str()?, r.str()?);
            let (flags, boost) = (r.u8()?, r.u8()? as f32 / 10.0);
            match CodePattern::new(&pn, &k, &m, &e, flags, boost) {
                Ok(p) => patterns.push(p),
                Err(e) => return Some(Err(e)),
            }
        }
        let nx = r.u32()? as usize;
        let nx = r.count(nx, 6)?;
        let mut prefixes = Vec::with_capacity(nx);
        for _ in 0..nx {
            prefixes.push(PrefixRange { from: r.str()?, to: r.str()?, country: r.str()? });
        }
        if r.i != r.b.len() {
            return None;
        }
        Some(Ok(CodePack { id, name, locale, alphabet, notes, tokens, patterns, prefixes }))
    }

    /// Size of the pack in its file format, bytes.
    pub fn byte_len(&self) -> usize {
        self.to_bytes().len()
    }
}

/// Code packs compiled into the library, in registry order.
pub const BUILTIN_CODE_PACKS: &[(&str, &[u8])] = &[
    ("ham-q", include_bytes!("../assets/codes/ham-q.mcp")),
    ("ham-abbr", include_bytes!("../assets/codes/ham-abbr.mcp")),
    ("callsign", include_bytes!("../assets/codes/callsign.mcp")),
    ("contest", include_bytes!("../assets/codes/contest.mcp")),
    ("maritime", include_bytes!("../assets/codes/maritime.mcp")),
    ("aviation", include_bytes!("../assets/codes/aviation.mcp")),
    ("z-codes", include_bytes!("../assets/codes/z-codes.mcp")),
    ("ru-shch", include_bytes!("../assets/codes/ru-shch.mcp")),
];

/// The ham code packs (`ham-q`, `ham-abbr`, `callsign`, `contest`).
pub const HAM_CODE_PACKS: &[&str] = &["ham-q", "ham-abbr", "callsign", "contest"];

/// Index of a registered code pack.
pub type CodeId = u16;

/// Most code packs the registry holds (distinct contents, built-ins
/// included); re-registering an equal pack reuses its slot.
pub const MAX_CODE_PACKS: usize = 1024;

struct CodeRegistry {
    packs: Vec<&'static CodePack>,
    /// Index of the current pack per id.
    current: HashMap<String, CodeId>,
}

fn code_registry() -> &'static RwLock<CodeRegistry> {
    static R: OnceLock<RwLock<CodeRegistry>> = OnceLock::new();
    R.get_or_init(|| {
        let packs: Vec<&'static CodePack> =
            BUILTIN_CODE_PACKS.iter().map(|(name, b)| &*Box::leak(Box::new(CodePack::from_bytes(b).unwrap_or_else(|e| panic!("built-in code pack {name}: {e}"))))).collect();
        let current = packs.iter().enumerate().map(|(i, p)| (p.id.clone(), i as CodeId)).collect();
        RwLock::new(CodeRegistry { packs, current })
    })
}

/// Make a code pack available (by id in `ActiveCodes`); a pack with the
/// same id replaces the earlier one for later lookups, and one equal to a
/// loaded pack reuses its slot.
///
/// # Panics
/// When `MAX_CODE_PACKS` distinct packs are loaded (see `try_register_code_pack`).
pub fn register_code_pack(p: CodePack) -> CodeId {
    try_register_code_pack(p).expect("code registry")
}

/// `register_code_pack`, with `CodePackError::Full` once the registry is full.
pub fn try_register_code_pack(p: CodePack) -> Result<CodeId, CodePackError> {
    let mut r = code_registry().write().unwrap_or_else(|e| e.into_inner());
    let i = match r.packs.iter().position(|q| **q == p) {
        Some(i) => i as CodeId,
        None if r.packs.len() >= MAX_CODE_PACKS => return Err(CodePackError::Full),
        None => {
            r.packs.push(Box::leak(Box::new(p)));
            (r.packs.len() - 1) as CodeId
        }
    };
    let id = r.packs[i as usize].id.clone();
    r.current.insert(id, i);
    Ok(i)
}

/// The current registered code pack with this id.
pub fn find_code_pack(id: &str) -> Option<CodeId> {
    code_registry().read().unwrap_or_else(|e| e.into_inner()).current.get(id).copied()
}

pub fn code_pack(id: CodeId) -> &'static CodePack {
    code_registry().read().unwrap_or_else(|e| e.into_inner()).packs[id as usize]
}

/// Every registered code pack (the current one per id).
pub fn registered_code_packs() -> Vec<&'static CodePack> {
    let r = code_registry().read().unwrap_or_else(|e| e.into_inner());
    let mut ids: Vec<CodeId> = r.current.values().copied().collect();
    ids.sort_unstable();
    ids.into_iter().map(|i| r.packs[i as usize]).collect()
}

/// Up to this many code packs can be active at once.
pub const MAX_ACTIVE_CODES: usize = 12;

/// The code packs a decoder uses. Empty: none (plain decoding).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct ActiveCodes {
    ids: [CodeId; MAX_ACTIVE_CODES],
    n: u8,
}

impl ActiveCodes {
    /// Code packs by id (each must be registered); duplicates are dropped.
    /// `"ham"` stands for `ham-q, ham-abbr, callsign, contest`; `"none"`
    /// adds nothing.
    pub fn from_ids<S: AsRef<str>>(ids: &[S]) -> Result<Self, String> {
        let mut a = ActiveCodes::default();
        for s in ids {
            let s = s.as_ref().trim();
            let group: Vec<&str> = match s {
                "" | "none" => vec![],
                "ham" => HAM_CODE_PACKS.to_vec(),
                s => vec![s],
            };
            for g in group {
                let id = find_code_pack(g).ok_or_else(|| format!("code pack {g:?} is not loaded"))?;
                if a.list().contains(&id) {
                    continue;
                }
                if a.n as usize == MAX_ACTIVE_CODES {
                    return Err(format!("at most {MAX_ACTIVE_CODES} code packs can be active"));
                }
                a.ids[a.n as usize] = id;
                a.n += 1;
            }
        }
        Ok(a)
    }

    pub fn list(&self) -> &[CodeId] {
        &self.ids[..self.n as usize]
    }

    pub fn is_empty(&self) -> bool {
        self.n == 0
    }

    pub fn packs(&self) -> Vec<&'static CodePack> {
        self.list().iter().map(|&i| code_pack(i)).collect()
    }

    /// The compiled token automaton of these packs (cached per set).
    pub fn set(&self) -> Option<&'static CodeSet> {
        if self.is_empty() {
            return None;
        }
        static CACHE: OnceLock<RwLock<HashMap<ActiveCodes, &'static CodeSet>>> = OnceLock::new();
        let cache = CACHE.get_or_init(Default::default);
        if let Some(s) = cache.read().expect("code cache").get(self) {
            return Some(s);
        }
        let s: &'static CodeSet = Box::leak(Box::new(CodeSet::new(&self.packs())));
        cache.write().expect("code cache").insert(*self, s);
        Some(s)
    }
}

impl Serialize for ActiveCodes {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let ids: Vec<&str> = self.list().iter().map(|&i| code_pack(i).id.as_str()).collect();
        ids.serialize(s)
    }
}

impl<'de> Deserialize<'de> for ActiveCodes {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let ids = Vec::<String>::deserialize(d)?;
        ActiveCodes::from_ids(&ids).map_err(serde::de::Error::custom)
    }
}

/// A recognised token in the decoded text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TokenInfo {
    /// The word as decoded (cut numbers as sent).
    pub text: String,
    pub start_s: f64,
    pub end_s: f64,
    /// Code pack id, e.g. `"ham-q"`.
    pub pack: String,
    /// `q-code`, `q-question`, `abbreviation`, `prosign`, `callsign`,
    /// `number`, `report`, `exchange`, `distress`, `z-code`, ...
    pub kind: String,
    /// Meaning in English.
    pub meaning: String,
    /// Normalised value: the digits of a cut number (`A4` -> `14`), the
    /// country of a call sign.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
}

/// State of the token automaton: no word can match any more.
pub const CODE_DEAD: u32 = u32::MAX;

#[derive(Debug, Default)]
struct Dstate {
    next: Vec<(char, u32)>,
    /// Literal token accepted here: (pack, token).
    token: Option<(u16, u32)>,
    /// Patterns accepted here (bit per pattern of the set).
    pats: u32,
}

/// The active code packs compiled into one deterministic automaton over the
/// decoded characters: a trie of the literal tokens run in parallel with
/// every pattern.
#[derive(Debug)]
pub struct CodeSet {
    packs: Vec<&'static CodePack>,
    /// (pack, pattern) per pattern bit.
    pats: Vec<(u16, usize)>,
    states: Vec<Dstate>,
    prefixes: Vec<(u16, PrefixRange)>,
}

impl CodeSet {
    pub fn new(packs: &[&'static CodePack]) -> CodeSet {
        // literal trie: children per node, the first pack listing a token wins
        type TrieNode = (HashMap<char, u32>, Option<(u16, u32)>);
        let mut trie: Vec<TrieNode> = vec![(HashMap::new(), None)];
        let mut chars: Vec<char> = vec![];
        for (pi, p) in packs.iter().enumerate() {
            for (ti, t) in p.tokens.iter().enumerate() {
                let mut n = 0u32;
                for ch in t.text.chars() {
                    chars.push(ch);
                    let next = trie.len() as u32;
                    n = *trie[n as usize].0.entry(ch).or_insert(next);
                    if n == next {
                        trie.push((HashMap::new(), None));
                    }
                }
                trie[n as usize].1.get_or_insert((pi as u16, ti as u32));
            }
        }
        let mut pats: Vec<(u16, usize)> = vec![];
        for (pi, p) in packs.iter().enumerate() {
            for (k, pat) in p.patterns.iter().enumerate() {
                if pats.len() < 32 {
                    pats.push((pi as u16, k));
                    chars.extend(pat.chars());
                }
            }
        }
        chars.sort_unstable();
        chars.dedup();
        let pat = |i: usize| &packs[pats[i].0 as usize].patterns[pats[i].1];
        let offs: Vec<Vec<usize>> = (0..pats.len()).map(|i| pat(i).offsets()).collect();
        type Key = (u32, Vec<u64>);
        let start: Key = (0, (0..pats.len()).map(|i| pat(i).start(&offs[i])).collect());
        let mut index: HashMap<Key, u32> = HashMap::new();
        let mut keys: Vec<Key> = vec![start.clone()];
        index.insert(start, 0);
        let mut states: Vec<Dstate> = vec![];
        let mut q = 0;
        while q < keys.len() {
            let (tn, ref sets) = keys[q].clone();
            let mut d = Dstate::default();
            if tn != CODE_DEAD {
                d.token = trie[tn as usize].1;
            }
            for (i, &s) in sets.iter().enumerate() {
                if s >> offs[i][pat(i).items.len()] & 1 == 1 {
                    d.pats |= 1 << i;
                }
            }
            for &ch in &chars {
                let t2 = if tn == CODE_DEAD { CODE_DEAD } else { trie[tn as usize].0.get(&ch).copied().unwrap_or(CODE_DEAD) };
                let s2: Vec<u64> = sets.iter().enumerate().map(|(i, &s)| if s == 0 { 0 } else { pat(i).step(&offs[i], s, ch) }).collect();
                if t2 == CODE_DEAD && s2.iter().all(|&s| s == 0) {
                    continue;
                }
                let k: Key = (t2, s2);
                let id = match index.get(&k) {
                    Some(&id) => id,
                    None => {
                        let id = keys.len() as u32;
                        index.insert(k.clone(), id);
                        keys.push(k);
                        id
                    }
                };
                d.next.push((ch, id));
            }
            states.push(d);
            q += 1;
        }
        let mut prefixes = vec![];
        for (pi, p) in packs.iter().enumerate() {
            for r in &p.prefixes {
                prefixes.push((pi as u16, r.clone()));
            }
        }
        CodeSet { packs: packs.to_vec(), pats, states, prefixes }
    }

    /// Number of automaton states.
    pub fn len(&self) -> usize {
        self.states.len()
    }

    pub fn is_empty(&self) -> bool {
        self.states.is_empty()
    }

    /// The state after reading `text` (one decoded character, possibly
    /// several chars such as `<SK>`) from `state`.
    pub fn step(&self, mut state: u32, text: &str) -> u32 {
        for ch in text.chars() {
            if state == CODE_DEAD {
                return CODE_DEAD;
            }
            let n = &self.states[state as usize].next;
            state = n.binary_search_by(|(c, _)| c.cmp(&ch)).map_or(CODE_DEAD, |i| n[i].1);
        }
        state
    }

    fn pattern(&self, bit: usize) -> &CodePattern {
        let (p, k) = self.pats[bit];
        &self.packs[p as usize].patterns[k]
    }

    /// Whether the state accepts anything (before the flag checks).
    pub fn accepts(&self, state: u32) -> bool {
        state != CODE_DEAD && (self.states[state as usize].token.is_some() || self.states[state as usize].pats != 0)
    }

    /// Bonus multiplier of a complete word ending in `state` (0: not a
    /// token). `word` is asked for only when a pattern needs its text.
    pub fn word_boost(&self, state: u32, word: impl FnOnce() -> String) -> f32 {
        if state == CODE_DEAD {
            return 0.0;
        }
        let d = &self.states[state as usize];
        let mut best = d.token.map_or(0.0, |(p, t)| {
            let tk = &self.packs[p as usize].tokens[t as usize];
            tk.boost * short_factor(tk.text.chars().count())
        });
        if d.pats == 0 {
            return best;
        }
        let w = word();
        let f = short_factor(w.chars().count());
        for bit in 0..self.pats.len() {
            if d.pats >> bit & 1 == 1 {
                let p = self.pattern(bit);
                if p.boost * f > best && self.flags_ok(p, &w) {
                    best = p.boost * f;
                }
            }
        }
        best
    }

    fn flags_ok(&self, p: &CodePattern, w: &str) -> bool {
        (p.flags & PAT_NEED_DIGIT == 0 || w.chars().any(|c| c.is_ascii_digit())) && (p.flags & PAT_CALLSIGN == 0 || self.country(w).is_some())
    }

    /// Recognise one word: (pack, kind, meaning, value).
    pub fn match_word(&self, word: &str) -> Option<(String, String, String, Option<String>)> {
        let s = self.step(0, word);
        if s == CODE_DEAD {
            return None;
        }
        let d = &self.states[s as usize];
        if let Some((p, t)) = d.token {
            let pk = self.packs[p as usize];
            let tk = &pk.tokens[t as usize];
            let value = (tk.kind == "report").then(|| cut_digits(word)).filter(|v| v != word);
            return Some((pk.id.clone(), tk.kind.clone(), tk.meaning.clone(), value));
        }
        for bit in 0..self.pats.len() {
            if d.pats >> bit & 1 == 0 {
                continue;
            }
            let p = self.pattern(bit);
            if !self.flags_ok(p, word) {
                continue;
            }
            let pk = self.packs[self.pats[bit].0 as usize];
            if p.flags & PAT_CALLSIGN != 0 {
                let (country, prefix) = self.country(word).expect("checked");
                let meaning = format!("{}: {country} (prefix {prefix})", p.meaning);
                return Some((pk.id.clone(), p.kind.clone(), meaning, Some(country.to_string())));
            }
            let value = (p.flags & PAT_CUT != 0).then(|| cut_digits(word));
            return Some((pk.id.clone(), p.kind.clone(), p.meaning.clone(), value));
        }
        None
    }

    /// Country of a call sign from the prefix tables: the longest amateur
    /// prefix (`KH6`), else the narrowest ITU series holding the call's
    /// first two characters plus its third if it is a letter (`DL1ABC` ->
    /// `DLA` in `DA-DR`); a call like `K1ABC` or `G4ABC` falls back to its
    /// first letter's series. Portable forms: `EA8/DL1ABC` uses `EA8`,
    /// `DL1ABC/P` and `DL1ABC/3` use `DL1ABC`.
    pub fn country(&self, call: &str) -> Option<(&str, String)> {
        country_in(self.prefixes.iter().map(|(_, r)| r), call)
    }
}

/// `CodeSet::country` over any list of prefix ranges.
pub fn country_in<'a>(ranges: impl Iterator<Item = &'a PrefixRange> + Clone, call: &str) -> Option<(&'a str, String)> {
    let call = call.trim().to_ascii_uppercase();
    let base = match call.split_once('/') {
        // `EA8/DL1ABC`: the country is EA8's; `DL1ABC/P`, `DL1ABC/3`: DL1ABC's
        Some((a, b)) => {
            let call_like = |s: &str| s.len() >= 3 && s.chars().any(|c| c.is_ascii_digit());
            let prefix_first = a.len() <= 4 && call_like(b) && b.len() > a.len();
            if !prefix_first && !call_like(a) {
                return None;
            }
            a.to_string()
        }
        None => call,
    };
    let cs: Vec<char> = base.chars().collect();
    if cs.len() < 2 || !cs.iter().all(|c| c.is_ascii_alphanumeric()) {
        return None;
    }
    // amateur prefixes: longest literal prefix
    let lit = ranges.clone().filter(|r| r.to.is_empty() && base.starts_with(r.from.as_str())).max_by_key(|r| r.from.len());
    if let Some(r) = lit {
        return Some((r.country.as_str(), r.from.clone()));
    }
    let pad = |s: &str, fill: char| -> String {
        let mut v: Vec<char> = s.chars().collect();
        while v.len() < 3 {
            v.push(fill);
        }
        v.into_iter().collect()
    };
    let series = |key: &str| {
        ranges
            .clone()
            .filter(|r| !r.to.is_empty())
            .filter(|r| pad(&r.from, 'A').as_str() <= key && key <= pad(&r.to, 'Z').as_str())
            .min_by_key(|r| range_width(&pad(&r.from, 'A'), &pad(&r.to, 'Z')))
    };
    let third = cs.get(2).copied().filter(|c| c.is_ascii_alphabetic()).unwrap_or('A');
    let key: String = [cs[0], cs[1], third].iter().collect();
    let hit = series(&key).or_else(|| (cs[0].is_ascii_alphabetic() && cs[1].is_ascii_digit()).then(|| series(&format!("{}AA", cs[0]))).flatten());
    // shown prefix: up to the first digit after the first character
    let end = cs.iter().skip(1).position(|c| c.is_ascii_digit()).map_or(cs.len().min(2), |p| p + 2);
    hit.map(|r| (r.country.as_str(), cs[..end].iter().collect()))
}

fn range_width(a: &str, b: &str) -> u64 {
    let v = |s: &str| s.chars().fold(0u64, |acc, c| acc * 64 + (c as u64 % 64));
    v(b).saturating_sub(v(a))
}

/// Short tokens earn less: a one- or two-character word is easy to make
/// by misreading a gap, so its bonus would pull the beam towards splits.
fn short_factor(chars: usize) -> f32 {
    match chars {
        0 | 1 => SHORT1,
        2 => SHORT2,
        _ => 1.0,
    }
}
const SHORT1: f32 = 0.25;
const SHORT2: f32 = 0.6;

/// Digits of a contest number with cut digits: T/O = 0, A = 1, U = 2,
/// V = 3, E = 5, B/G = 7, D = 8, N = 9; other characters unchanged.
pub fn cut_digits(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'T' | 'O' => '0',
            'A' => '1',
            'U' => '2',
            'V' => '3',
            'E' => '5',
            'B' | 'G' => '7',
            'D' => '8',
            'N' => '9',
            c => c,
        })
        .collect()
}

/// Recognised tokens of a reading: each word (characters between word
/// breaks) matched against the code set.
pub fn annotate(tokens: &[Token], set: &CodeSet) -> Vec<TokenInfo> {
    let mut out = vec![];
    let mut word = String::new();
    let (mut a, mut b) = (0.0, 0.0);
    let mut close = |word: &mut String, a: f64, b: f64| {
        if !word.is_empty() {
            if let Some((pack, kind, meaning, value)) = set.match_word(word) {
                out.push(TokenInfo { text: word.clone(), start_s: a, end_s: b, pack, kind, meaning, value });
            }
            word.clear();
        }
    };
    for t in tokens {
        if t.text == " " {
            close(&mut word, a, b);
            continue;
        }
        if word.is_empty() {
            a = t.start_s;
        }
        b = t.end_s;
        word.push_str(&t.text);
    }
    close(&mut word, a, b);
    out
}

/// Recognised tokens of plain text (no times).
pub fn annotate_text(text: &str, set: &CodeSet) -> Vec<TokenInfo> {
    text.split_whitespace()
        .filter_map(|w| set.match_word(w).map(|(pack, kind, meaning, value)| TokenInfo { text: w.into(), start_s: 0.0, end_s: 0.0, pack, kind, meaning, value }))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(ids: &[&str]) -> &'static CodeSet {
        ActiveCodes::from_ids(ids).expect("built-in code packs").set().expect("non-empty")
    }

    #[test]
    fn builtin_packs_load_and_round_trip() {
        for (name, b) in BUILTIN_CODE_PACKS {
            let p = CodePack::from_bytes(b).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(&p.id, name);
            assert_eq!(p.to_bytes(), b.to_vec(), "{name}");
            assert!(!p.tokens.is_empty() || !p.patterns.is_empty(), "{name}");
        }
        assert!(matches!(CodePack::from_bytes(b"MPK1\x01\x00"), Err(CodePackError::Magic)));
        assert!(matches!(CodePack::from_bytes(b"MCP1\x09\x00"), Err(CodePackError::Version(9))));
    }

    #[test]
    fn trie_matches_whole_tokens_only() {
        let s = set(&["ham-q", "ham-abbr"]);
        let (pack, kind, meaning, _) = s.match_word("QTH").expect("QTH");
        assert_eq!((pack.as_str(), kind.as_str()), ("ham-q", "q-code"));
        assert!(meaning.contains("location"), "{meaning}");
        assert!(s.match_word("QT").is_none());
        assert!(s.match_word("QTHX").is_none());
        assert_eq!(s.match_word("TNX").expect("TNX").1, "abbreviation");
        assert_eq!(s.match_word("<SK>").expect("SK").1, "prosign");
        // prefixes of tokens stay live in the automaton, other words die
        assert!(s.step(0, "QR") != CODE_DEAD && !s.accepts(s.step(0, "QR")));
        assert_eq!(s.step(0, "XQ"), CODE_DEAD);
        assert!(s.word_boost(s.step(0, "QRZ"), String::new) > 0.0);
        assert_eq!(s.word_boost(s.step(0, "HOUSE"), String::new), 0.0);
    }

    #[test]
    fn q_code_question_forms() {
        let s = set(&["ham-q"]);
        let (_, kind, meaning, _) = s.match_word("QRS?").expect("QRS?");
        assert_eq!(kind, "q-question");
        assert!(meaning.ends_with('?'), "{meaning}");
        let (_, kind, meaning, _) = s.match_word("QRS").expect("QRS");
        assert_eq!(kind, "q-code");
        assert!(!meaning.ends_with('?'), "{meaning}");
        assert_eq!(s.match_word("QRZ?").expect("QRZ?").2, "Who is calling me?");
    }

    #[test]
    fn cut_numbers_are_recognised_with_their_value() {
        let s = set(&["contest"]);
        let m = |w: &str| s.match_word(w).map(|(_, k, _, v)| (k, v));
        assert_eq!(m("5NN"), Some(("report".into(), Some("599".into()))));
        assert_eq!(m("A4"), Some(("number".into(), Some("14".into()))));
        assert_eq!(m("TT1"), Some(("number".into(), Some("001".into()))));
        assert_eq!(m("5NNA4"), Some(("exchange".into(), Some("59914".into()))));
        assert_eq!(m("579"), Some(("report".into(), Some("579".into()))));
        // all cut letters but no digit: an English word, not a number
        assert_eq!(m("TEN"), None);
        assert_eq!(m("NET"), None);
        assert_eq!(cut_digits("ENN"), "599");
    }

    #[test]
    fn prefix_to_country() {
        let s = set(&["callsign"]);
        let c = |w: &str| s.country(w).map(|(c, p)| (c.to_string(), p));
        assert_eq!(c("DL1ABC"), Some(("Germany".into(), "DL1".into())));
        assert_eq!(c("K1ABC").map(|x| x.0), Some("United States".into()));
        assert_eq!(c("G4IRN").map(|x| x.0), Some("United Kingdom".into()));
        assert_eq!(c("E73A").map(|x| x.0), Some("Bosnia and Herzegovina".into()));
        assert_eq!(c("9A2AA").map(|x| x.0), Some("Croatia".into()));
        assert_eq!(c("4X4DZ").map(|x| x.0), Some("Israel".into()));
        assert_eq!(c("2E0XYZ").map(|x| x.0), Some("United Kingdom".into()));
        assert_eq!(c("3DA0RS").map(|x| x.0), Some("Eswatini".into()));
        assert_eq!(c("3D2AG").map(|x| x.0), Some("Fiji".into()));
        assert_eq!(c("HB9CA").map(|x| x.0), Some("Switzerland".into()));
        assert_eq!(c("HB0X").map(|x| x.0), Some("Liechtenstein".into()));
        assert_eq!(c("KH6ABC").map(|x| x.0), Some("Hawaii (United States)".into()));
        assert_eq!(c("EA8RM").map(|x| x.0), Some("Canary Islands (Spain)".into()));
        assert_eq!(c("BV2XX").map(|x| x.0), Some("Taiwan".into()));
        assert_eq!(c("BY1AA").map(|x| x.0), Some("China".into()));
        assert_eq!(c("UA9CDC").map(|x| x.0), Some("Asiatic Russia".into()));
        assert_eq!(c("VK2GR").map(|x| x.0), Some("Australia".into()));
        assert_eq!(c("ZL1BQD").map(|x| x.0), Some("New Zealand".into()));
        assert_eq!(c("A61AB").map(|x| x.0), Some("United Arab Emirates".into()));
        assert_eq!(c("DL1ABC/P").map(|x| x.0), Some("Germany".into()));
        assert_eq!(c("EA8/DL1ABC").map(|x| x.0), Some("Canary Islands (Spain)".into()));
        let (_, kind, meaning, value) = s.match_word("OH8X").expect("call");
        assert_eq!(kind, "callsign");
        assert!(meaning.contains("Finland"), "{meaning}");
        assert_eq!(value.as_deref(), Some("Finland"));
        assert!(s.match_word("HOUSE").is_none());
        assert!(s.match_word("5NN").is_none());
    }

    #[test]
    fn shch_codes_in_cyrillic() {
        let s = set(&["ru-shch"]);
        let (pack, kind, meaning, _) = s.match_word("ЩРЗ?").expect("ЩРЗ?");
        assert_eq!((pack.as_str(), kind.as_str()), ("ru-shch", "q-question"));
        assert!(meaning.contains("QRZ?"), "{meaning}");
        assert!(s.match_word("ЩТХ").is_some());
        assert!(s.match_word("QTH").is_none());
    }

    #[test]
    fn annotate_words_with_times() {
        let s = set(&["ham-q", "ham-abbr", "callsign", "contest"]);
        let mk = |t: &str, a: f64| Token { text: t.into(), raw: String::new(), start_s: a, end_s: a + 0.1 };
        let toks: Vec<Token> = "QRZ? DL1ABC 5NN A4".chars().enumerate().map(|(i, c)| mk(&c.to_string(), i as f64)).collect();
        let out = annotate(&toks, s);
        let texts: Vec<&str> = out.iter().map(|t| t.text.as_str()).collect();
        assert_eq!(texts, ["QRZ?", "DL1ABC", "5NN", "A4"]);
        assert_eq!(out[1].start_s, 5.0);
        assert_eq!(out[1].end_s, 10.1);
        assert_eq!(out[1].value.as_deref(), Some("Germany"));
    }

    #[test]
    fn active_codes_serde_and_groups() {
        let a = ActiveCodes::from_ids(&["ham"]).expect("ham");
        assert_eq!(a.list().len(), 4);
        let j = serde_json::to_string(&a).expect("json");
        assert_eq!(j, r#"["ham-q","ham-abbr","callsign","contest"]"#);
        let b: ActiveCodes = serde_json::from_str(&j).expect("back");
        assert_eq!(a, b);
        assert!(ActiveCodes::from_ids(&["nope"]).is_err());
        assert!(ActiveCodes::from_ids(&["none"]).expect("none").is_empty());
    }

    #[test]
    fn pattern_syntax() {
        let p = CodePattern::new("t", "k", "m", "[A-Z]{2}[0-9]?X+", 0, 1.0).expect("compiles");
        assert!(p.matches_shape("ABX"));
        assert!(p.matches_shape("AB1XXX"));
        assert!(!p.matches_shape("A1X"));
        assert!(CodePattern::new("t", "k", "m", "[A-Z", 0, 1.0).is_err());
        assert!(CodePattern::new("t", "k", "m", "A{3,1}", 0, 1.0).is_err());
    }
}
