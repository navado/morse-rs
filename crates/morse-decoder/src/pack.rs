//! Language packs: a code table plus a character n-gram model (and, for
//! some languages, a syllable list or a codebook), in one small versioned
//! binary file.
//!
//! ITU Latin with the English + amateur-radio prior is built in (`en`).
//! Other packs are produced by `build-pack` (morse-eval), live in `packs/`
//! and are loaded with `Pack::from_bytes`; the host fetches the file, the
//! core never touches the disk or the network for them.
//!
//! Format `MPK1` (little endian; strings are u16 length + UTF-8):
//!
//! ```text
//! magic "MPK1", u16 version
//! str id, str name, str lang, str notes
//! u8 table kind, str table id, u16 entries, entries x (str code, str text)
//! u8 has_lm; if 1: u16 S, S x str symbol, S*S u8 bigram (-ln p / STEP),
//!     u32 contexts, contexts x (u16 a, u16 b, u8 backoff, u16 n, n x (u16 c, u8 q))
//! u32 words, words x (str word, f32 ln freq)
//! u32 codebook, codebook x (u16 code, u32 char)
//! ```

use std::collections::HashMap;
use std::sync::{OnceLock, RwLock};

use morse_core::{CodeTable, Codebook, TableKind, Unit};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::prior::Prior;

const MAGIC: &[u8; 4] = b"MPK1";
/// Format version written by this library.
pub const PACK_VERSION: u16 = 1;
/// Largest pack accepted (bytes).
pub const MAX_PACK_BYTES: usize = 300 * 1024;
/// Quantisation step of `-ln p` and back-off weights, nats.
const STEP: f32 = 0.06;

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum PackError {
    #[error("not a pack (bad magic)")]
    Magic,
    #[error("pack version {0} is newer than this decoder ({PACK_VERSION})")]
    Version(u16),
    #[error("pack is {0} bytes; the limit is {MAX_PACK_BYTES}")]
    TooLarge(usize),
    #[error("truncated or corrupt pack")]
    Corrupt,
    #[error("bad table: {0}")]
    Table(String),
    #[error("the pack registry is full ({MAX_PACKS} packs)")]
    Full,
}

/// Character trigram model over a pack's symbols: Witten-Bell
/// interpolation, stored as a dense bigram plus the trigrams seen in
/// training and a back-off weight per seen context.
#[derive(Debug, Clone, PartialEq)]
pub struct NgramLm {
    symbols: Vec<String>,
    index: HashMap<String, u16>,
    bigram: Vec<u8>,
    backoff: HashMap<u32, u8>,
    tri: HashMap<u32, u8>,
}

impl NgramLm {
    pub fn symbols(&self) -> usize {
        self.symbols.len()
    }

    /// Symbol for punctuation-like units the model does not list, prosigns,
    /// unknown groups and other scripts.
    pub fn other(&self) -> usize {
        self.symbols.len() - 1
    }

    /// Symbol of a decoded character's text.
    pub fn sym(&self, text: &str) -> usize {
        if text == " " {
            return 0;
        }
        self.index.get(text).map_or(self.other(), |&i| i as usize)
    }

    /// `ln P(c | a b)`.
    pub fn logp(&self, a: usize, b: usize, c: usize) -> f32 {
        let s = self.symbols.len();
        let ab = (a * s + b) as u32;
        if let Some(&q) = self.tri.get(&(ab * s as u32 + c as u32)) {
            return -(q as f32 + 0.5) * STEP;
        }
        let bo = self.backoff.get(&ab).map_or(0.0, |&q| q as f32 * STEP);
        -bo - (self.bigram[b * s + c] as f32 + 0.5) * STEP
    }

    /// Symbols of a text in table units (see `CodeTable::units`).
    pub fn encode_text(&self, table: &CodeTable, text: &str) -> Vec<usize> {
        table
            .units(text)
            .into_iter()
            .map(|u| match u {
                Unit::Space => 0,
                Unit::Char(i) => self.sym(&table.entries()[i].1),
                _ => self.other(),
            })
            .collect()
    }

    /// Train on texts with weights. Symbols: space, every table entry, other.
    pub fn train(table: &CodeTable, texts: &[(&str, f64)], min_count: f64) -> NgramLm {
        let mut symbols = vec![" ".to_string()];
        for (_, t) in table.entries() {
            if !symbols.contains(t) {
                symbols.push(t.clone());
            }
        }
        symbols.push(String::new());
        let index: HashMap<String, u16> = symbols.iter().enumerate().skip(1).map(|(i, s)| (s.clone(), i as u16)).collect();
        let mut lm = NgramLm { symbols, index, bigram: vec![], backoff: HashMap::new(), tri: HashMap::new() };
        let s = lm.symbols.len();
        let mut c3: HashMap<(usize, usize), HashMap<usize, f64>> = HashMap::new();
        let mut c2 = vec![0.0f64; s * s];
        for (text, w) in texts {
            let (mut a, mut b) = (0usize, 0usize);
            for c in lm.encode_text(table, text) {
                if c == 0 && b == 0 {
                    continue;
                }
                *c3.entry((a, b)).or_default().entry(c).or_default() += w;
                c2[b * s + c] += w;
                (a, b) = (b, c);
            }
        }
        let mut c1 = vec![0.0f64; s];
        for b in 0..s {
            for c in 0..s {
                c1[c] += c2[b * s + c];
            }
        }
        let n1: f64 = c1.iter().sum();
        let p1: Vec<f64> = c1.iter().map(|&x| (x + 1.0) / (n1 + s as f64)).collect();
        let q = |p: f64| (-p.ln() / STEP as f64).floor().clamp(0.0, 255.0) as u8;
        let mut p2 = vec![0.0f64; s * s];
        for b in 0..s {
            let row = &c2[b * s..(b + 1) * s];
            let total: f64 = row.iter().sum();
            let types = row.iter().filter(|&&x| x > 0.0).count() as f64;
            for c in 0..s {
                p2[b * s + c] = if total > 0.0 { (row[c] + types * p1[c]) / (total + types) } else { p1[c] };
            }
        }
        lm.bigram = p2.iter().map(|&p| q(p)).collect();
        for (&(a, b), row) in &c3 {
            let total: f64 = row.values().sum();
            if total < min_count {
                continue;
            }
            let types = row.len() as f64;
            let lambda = types / (total + types);
            let ab = (a * s + b) as u32;
            lm.backoff.insert(ab, (-lambda.ln() / STEP as f64).round().clamp(0.0, 255.0) as u8);
            for (&c, &n) in row {
                if n < min_count {
                    continue;
                }
                let p = (n + types * p2[b * s + c]) / (total + types);
                lm.tri.insert(ab * s as u32 + c as u32, q(p));
            }
        }
        lm
    }

    fn write(&self, w: &mut Vec<u8>) {
        let s = self.symbols.len();
        w.extend_from_slice(&(s as u16).to_le_bytes());
        for sym in &self.symbols {
            put_str(w, sym);
        }
        w.extend_from_slice(&self.bigram);
        let mut ctx: Vec<(u32, u8)> = self.backoff.iter().map(|(&k, &v)| (k, v)).collect();
        ctx.sort();
        let mut tri: HashMap<u32, Vec<(u16, u8)>> = HashMap::new();
        for (&k, &q) in &self.tri {
            tri.entry(k / s as u32).or_default().push(((k % s as u32) as u16, q));
        }
        w.extend_from_slice(&(ctx.len() as u32).to_le_bytes());
        for (ab, bo) in ctx {
            w.extend_from_slice(&((ab / s as u32) as u16).to_le_bytes());
            w.extend_from_slice(&((ab % s as u32) as u16).to_le_bytes());
            w.push(bo);
            let mut row = tri.remove(&ab).unwrap_or_default();
            row.sort();
            w.extend_from_slice(&(row.len() as u16).to_le_bytes());
            for (c, q) in row {
                w.extend_from_slice(&c.to_le_bytes());
                w.push(q);
            }
        }
    }

    fn read(r: &mut Reader) -> Option<NgramLm> {
        let s = r.u16()? as usize;
        if s < 2 {
            return None;
        }
        let s = r.count(s, 2)?;
        let symbols: Vec<String> = (0..s).map(|_| r.str()).collect::<Option<_>>()?;
        let index = symbols.iter().enumerate().skip(1).map(|(i, x)| (x.clone(), i as u16)).collect();
        let bigram = r.bytes(s * s)?.to_vec();
        let n = r.u32()? as usize;
        let n = r.count(n, 7)?;
        let mut backoff = HashMap::new();
        let mut tri = HashMap::new();
        for _ in 0..n {
            let (a, b) = (r.u16()? as usize, r.u16()? as usize);
            if a >= s || b >= s {
                return None;
            }
            let ab = (a * s + b) as u32;
            backoff.insert(ab, r.u8()?);
            for _ in 0..r.u16()? {
                let c = r.u16()? as usize;
                if c >= s {
                    return None;
                }
                tri.insert(ab * s as u32 + c as u32, r.u8()?);
            }
        }
        Some(NgramLm { symbols, index, bigram, backoff, tri })
    }
}

/// A language pack. `en` (ITU Latin, English + amateur-radio prior) is
/// built in; the others come from `Pack::from_bytes`.
#[derive(Debug, Clone, PartialEq)]
pub struct Pack {
    /// Short id used on the command line and in configs, e.g. `"ru"`.
    pub id: String,
    pub name: String,
    /// BCP 47 language tag.
    pub lang: String,
    /// Sources and licences of the training text.
    pub notes: String,
    pub table: CodeTable,
    /// Character model; `None` for the built-in `en` (uses `Prior`).
    pub lm: Option<NgramLm>,
    /// Word or syllable list with ln frequencies (SKATS composition).
    pub words: Vec<(String, f32)>,
    pub codebook: Option<Codebook>,
    syllables: HashMap<char, f32>,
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
    fn f32(&mut self) -> Option<f32> {
        Some(f32::from_le_bytes(self.bytes(4)?.try_into().ok()?))
    }
    fn str(&mut self) -> Option<String> {
        let n = self.u16()? as usize;
        String::from_utf8(self.bytes(n)?.to_vec()).ok()
    }
    /// A count of items of at least `min_bytes` each, `None` when the rest
    /// of the input cannot hold that many (so no untrusted count reaches an
    /// allocation).
    fn count(&self, n: usize, min_bytes: usize) -> Option<usize> {
        (n.checked_mul(min_bytes)? <= self.b.len() - self.i).then_some(n)
    }
}

impl Pack {
    #[allow(clippy::too_many_arguments)]
    pub fn new(id: &str, name: &str, lang: &str, notes: &str, table: CodeTable, lm: Option<NgramLm>, words: Vec<(String, f32)>, codebook: Option<Codebook>) -> Pack {
        let syllables = words.iter().filter(|(w, _)| w.chars().count() == 1).map(|(w, f)| (w.chars().next().expect("one char"), *f)).collect();
        Pack { id: id.into(), name: name.into(), lang: lang.into(), notes: notes.into(), table, lm, words, codebook, syllables }
    }

    /// The built-in pack: ITU Latin with the English + ham prior.
    pub fn builtin_en() -> Pack {
        let notes = "ITU-R M.1677-1; prior from public-domain English (Project Gutenberg) and generated amateur-radio traffic";
        Pack::new("en", "English / ITU Latin (built in)", "en", notes, CodeTable::builtin("itu").expect("itu"), None, vec![], None)
    }

    pub fn is_builtin(&self) -> bool {
        self.lm.is_none() && self.id == "en"
    }

    pub fn kind(&self) -> TableKind {
        self.table.kind
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut w = MAGIC.to_vec();
        w.extend_from_slice(&PACK_VERSION.to_le_bytes());
        for s in [&self.id, &self.name, &self.lang, &self.notes] {
            put_str(&mut w, s);
        }
        w.push(self.table.kind.as_u8());
        put_str(&mut w, &self.table.id);
        w.extend_from_slice(&(self.table.entries().len() as u16).to_le_bytes());
        for (c, t) in self.table.entries() {
            put_str(&mut w, c);
            put_str(&mut w, t);
        }
        match &self.lm {
            Some(lm) => {
                w.push(1);
                lm.write(&mut w);
            }
            None => w.push(0),
        }
        w.extend_from_slice(&(self.words.len() as u32).to_le_bytes());
        for (s, f) in &self.words {
            put_str(&mut w, s);
            w.extend_from_slice(&f.to_le_bytes());
        }
        let cb = self.codebook.as_ref().map(|c| c.pairs()).unwrap_or_default();
        w.extend_from_slice(&(cb.len() as u32).to_le_bytes());
        for (k, c) in cb {
            w.extend_from_slice(&k.to_le_bytes());
            w.extend_from_slice(&(c as u32).to_le_bytes());
        }
        w
    }

    pub fn from_bytes(b: &[u8]) -> Result<Pack, PackError> {
        if b.len() > MAX_PACK_BYTES {
            return Err(PackError::TooLarge(b.len()));
        }
        if b.len() < 6 || &b[..4] != MAGIC {
            return Err(PackError::Magic);
        }
        let mut r = Reader { b, i: 4 };
        let v = r.u16().ok_or(PackError::Corrupt)?;
        if v > PACK_VERSION {
            return Err(PackError::Version(v));
        }
        Self::read(&mut r).ok_or(PackError::Corrupt)?
    }

    fn read(r: &mut Reader) -> Option<Result<Pack, PackError>> {
        let (id, name, lang, notes) = (r.str()?, r.str()?, r.str()?, r.str()?);
        let kind = TableKind::from_u8(r.u8()?)?;
        let tid = r.str()?;
        let n = r.u16()? as usize;
        let n = r.count(n, 4)?;
        let entries: Vec<(String, String)> = (0..n).map(|_| Some((r.str()?, r.str()?))).collect::<Option<_>>()?;
        let table = match CodeTable::new(&tid, kind, entries) {
            Ok(t) => t,
            Err(e) => return Some(Err(PackError::Table(e.to_string()))),
        };
        let lm = match r.u8()? {
            0 => None,
            _ => Some(NgramLm::read(r)?),
        };
        let nw = r.u32()? as usize;
        let nw = r.count(nw, 6)?;
        let words: Vec<(String, f32)> = (0..nw).map(|_| Some((r.str()?, r.f32()?))).collect::<Option<_>>()?;
        let nc = r.u32()? as usize;
        let nc = r.count(nc, 6)?;
        let mut pairs = Vec::with_capacity(nc);
        for _ in 0..nc {
            pairs.push((r.u16()?, char::from_u32(r.u32()?)?));
        }
        if r.i != r.b.len() {
            return None;
        }
        let codebook = (!pairs.is_empty()).then(|| Codebook::new(pairs));
        Some(Ok(Pack::new(&id, &name, &lang, &notes, table, lm, words, codebook)))
    }

    /// Decoded text of this pack's segment, composed for display (Wabun
    /// dakuten, Hangul syllables, Chinese telegraph groups).
    pub fn compose(&self, text: &str) -> String {
        let syl = (!self.syllables.is_empty()).then_some(&self.syllables);
        self.table.compose(text, syl, self.codebook.as_ref())
    }

    /// `ln P` of a text under this pack's model, per symbol (the built-in
    /// `en` uses the compiled prior).
    pub fn score_text(&self, text: &str) -> Option<f32> {
        let (mut a, mut b, mut sum, mut n) = (0usize, 0usize, 0.0f32, 0usize);
        match &self.lm {
            Some(lm) => {
                for c in lm.encode_text(&self.table, text) {
                    sum += lm.logp(a, b, c);
                    n += 1;
                    (a, b) = (b, c);
                }
            }
            None => {
                let p = Prior::builtin()?;
                for ch in text.chars() {
                    let c = crate::prior::sym(if ch.is_whitespace() { ' ' } else { ch });
                    sum += p.logp(a, b, c);
                    n += 1;
                    (a, b) = (b, c);
                }
            }
        }
        (n > 0).then(|| sum / n as f32)
    }
}

/// Index of a registered pack.
pub type PackId = u16;

/// Most packs the registry holds (distinct contents, the built-in `en`
/// included). Re-registering a pack equal to a loaded one reuses its slot.
pub const MAX_PACKS: usize = 1024;

struct Registry {
    packs: Vec<&'static Pack>,
    /// Index of the current pack per id.
    current: HashMap<String, PackId>,
}

fn registry() -> &'static RwLock<Registry> {
    static R: OnceLock<RwLock<Registry>> = OnceLock::new();
    R.get_or_init(|| {
        let en: &'static Pack = Box::leak(Box::new(Pack::builtin_en()));
        RwLock::new(Registry { packs: vec![en], current: HashMap::from([(en.id.clone(), 0)]) })
    })
}

/// Make a pack available to decoders (by id in `ActivePacks`). A pack with
/// the same id replaces the earlier one for later lookups; a pack equal to
/// one already loaded reuses its slot, so loading the same file again does
/// not grow memory. Packs live for the rest of the process.
///
/// # Panics
/// When the registry holds `MAX_PACKS` distinct packs; hosts that load
/// untrusted or many packs use `try_register_pack`.
pub fn register_pack(p: Pack) -> PackId {
    try_register_pack(p).expect("pack registry")
}

/// `register_pack`, with `PackError::Full` once `MAX_PACKS` distinct packs
/// are loaded.
pub fn try_register_pack(p: Pack) -> Result<PackId, PackError> {
    let mut r = registry().write().unwrap_or_else(|e| e.into_inner());
    let i = match r.packs.iter().position(|q| **q == p) {
        Some(i) => i as PackId,
        None if r.packs.len() >= MAX_PACKS => return Err(PackError::Full),
        None => {
            r.packs.push(Box::leak(Box::new(p)));
            (r.packs.len() - 1) as PackId
        }
    };
    let id = r.packs[i as usize].id.clone();
    r.current.insert(id, i);
    Ok(i)
}

/// The current registered pack with this id.
pub fn find_pack(id: &str) -> Option<PackId> {
    registry().read().unwrap_or_else(|e| e.into_inner()).current.get(id).copied()
}

pub fn pack(id: PackId) -> &'static Pack {
    registry().read().unwrap_or_else(|e| e.into_inner()).packs[id as usize]
}

/// Every registered pack (the current one per id), the built-in `en` first.
pub fn registered_packs() -> Vec<&'static Pack> {
    let r = registry().read().unwrap_or_else(|e| e.into_inner());
    let mut ids: Vec<PackId> = r.current.values().copied().collect();
    ids.sort_unstable();
    ids.into_iter().map(|i| r.packs[i as usize]).collect()
}

/// Up to this many packs can be active at once.
pub const MAX_ACTIVE: usize = 16;

/// The packs a decoder reads with, in order. Empty means the built-in
/// `en` alone (the default, identical to decoding without packs).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ActivePacks {
    ids: [PackId; MAX_ACTIVE],
    n: u8,
}

impl ActivePacks {
    /// Packs by id (each must be registered); duplicates are dropped.
    pub fn from_ids<S: AsRef<str>>(ids: &[S]) -> Result<Self, String> {
        let mut a = ActivePacks::default();
        for s in ids {
            let id = find_pack(s.as_ref()).ok_or_else(|| format!("pack {:?} is not loaded", s.as_ref()))?;
            if a.list().contains(&id) {
                continue;
            }
            if a.n as usize == MAX_ACTIVE {
                return Err(format!("at most {MAX_ACTIVE} packs can be active"));
            }
            a.ids[a.n as usize] = id;
            a.n += 1;
        }
        Ok(a)
    }

    pub fn list(&self) -> &[PackId] {
        &self.ids[..self.n as usize]
    }

    pub fn is_empty(&self) -> bool {
        self.n == 0
    }

    /// The packs, or the built-in `en` when none is set.
    pub fn packs(&self) -> Vec<&'static Pack> {
        if self.is_empty() {
            return vec![pack(0)];
        }
        self.list().iter().map(|&i| pack(i)).collect()
    }
}

impl Serialize for ActivePacks {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let ids: Vec<&str> = self.list().iter().map(|&i| pack(i).id.as_str()).collect();
        ids.serialize(s)
    }
}

impl<'de> Deserialize<'de> for ActivePacks {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let ids = Vec::<String>::deserialize(d)?;
        ActivePacks::from_ids(&ids).map_err(serde::de::Error::custom)
    }
}
