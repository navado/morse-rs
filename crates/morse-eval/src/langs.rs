//! Language packs built from openly licensed corpora (`packs/SOURCES.md`,
//! downloaded by `scripts/fetch-corpora.sh` into `data/lm/`), and the
//! multilingual held-out set: the last 10 % of every corpus is never used
//! for training and supplies the test texts.

use morse_core::{american_timeline, encode_with, timeline, CodeTable, TableKind, TimingParams};
use morse_decoder::{Pack, Pcm};
use morse_synth::{render_audio, ChannelParams, ToneParams};
use rand::rngs::StdRng;
use rand::{RngExt, SeedableRng};

/// A pack to build: id, language tag, table id, display name.
#[derive(Debug, Clone, Copy)]
pub struct PackSpec {
    pub id: &'static str,
    pub lang: &'static str,
    pub table: &'static str,
    pub name: &'static str,
}

pub const PACK_SPECS: &[PackSpec] = &[
    PackSpec { id: "ru", lang: "ru", table: "cyrillic-ru", name: "Russian (Cyrillic)" },
    PackSpec { id: "uk", lang: "uk", table: "cyrillic-uk", name: "Ukrainian (Cyrillic)" },
    PackSpec { id: "bg", lang: "bg", table: "cyrillic-bg", name: "Bulgarian (Cyrillic)" },
    PackSpec { id: "el", lang: "el", table: "greek", name: "Greek" },
    PackSpec { id: "he", lang: "he", table: "hebrew", name: "Hebrew" },
    PackSpec { id: "ar", lang: "ar", table: "arabic", name: "Arabic" },
    PackSpec { id: "fa", lang: "fa", table: "persian", name: "Persian" },
    PackSpec { id: "ja", lang: "ja", table: "wabun", name: "Japanese (Wabun kana)" },
    PackSpec { id: "ko", lang: "ko", table: "skats", name: "Korean (SKATS)" },
    PackSpec { id: "de", lang: "de", table: "latin-de", name: "German (Latin + Ä Ö Ü ß)" },
    PackSpec { id: "es", lang: "es", table: "latin-es", name: "Spanish (Latin + Ñ)" },
    PackSpec { id: "pl", lang: "pl", table: "latin-pl", name: "Polish (Latin + Polish letters)" },
    PackSpec { id: "sv", lang: "sv", table: "latin-sv", name: "Swedish (Latin + Å Ä Ö)" },
    PackSpec { id: "zh", lang: "zh", table: "ctc", name: "Chinese telegraph code (4-digit groups)" },
];

pub fn pack_spec(id: &str) -> Option<&'static PackSpec> {
    PACK_SPECS.iter().find(|s| s.id == id)
}

/// Share of each corpus held out for testing (its end).
pub const HELDOUT_SHARE: f64 = 0.1;

/// (training part, held-out part): the split is at a line break near
/// 90 % of the text.
pub fn split_corpus(text: &str) -> (&str, &str) {
    let mut cut = (text.len() as f64 * (1.0 - HELDOUT_SHARE)) as usize;
    while !text.is_char_boundary(cut) {
        cut += 1;
    }
    let cut = text[cut..].find('\n').map_or(cut, |i| cut + i + 1);
    (&text[..cut], &text[cut..])
}

/// Load the built packs from `dir` (`<id>.mpk`) and register them.
pub fn load_packs(dir: &std::path::Path) -> Vec<String> {
    let mut ids = vec![];
    for s in PACK_SPECS {
        if let Ok(b) = std::fs::read(dir.join(format!("{}.mpk", s.id))) {
            if let Ok(p) = Pack::from_bytes(&b) {
                morse_decoder::register_pack(p);
                ids.push(s.id.to_string());
            }
        }
    }
    ids
}

/// Text of the table's units (normalised: upper case, final forms, kana
/// splits), composed back the way the decoder outputs it. CER is measured
/// against this.
pub fn reference(pack: &Pack, text: &str) -> String {
    if let Some(cb) = &pack.codebook {
        return text.chars().filter(|&c| cb.code(c).is_some()).collect();
    }
    let t = &pack.table;
    let units = t.units(text);
    let mut s = String::new();
    for u in units {
        match u {
            morse_core::Unit::Char(i) => s.push_str(&t.entries()[i].1),
            morse_core::Unit::Space => s.push(' '),
            morse_core::Unit::Prosign(p) => {
                s.push('<');
                s.push_str(&p);
                s.push('>');
            }
            morse_core::Unit::Missing(_) => {}
        }
    }
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    pack.compose(&s)
}

/// Words of a held-out text usable in a pack's table (every unit encodes).
/// Japanese and Chinese are written without spaces: their runs are cut at
/// punctuation and into pieces of 2-6 kana or 2-4 Hanzi (one Hanzi is one
/// four-digit group, sent as one word each).
pub fn usable_words(pack: &Pack, text: &str) -> Vec<String> {
    let ok = |w: &str| {
        let u = pack.table.units(w);
        !u.is_empty() && u.iter().all(|x| matches!(x, morse_core::Unit::Char(_)))
    };
    match pack.table.kind {
        TableKind::Wabun | TableKind::Codebook => {
            let cb = pack.codebook.as_ref();
            let good = |c: char| match cb {
                Some(cb) => cb.code(c).is_some(),
                None => ok(&c.to_string()) && !matches!(c, '、' | '。' | '」' | '（' | '）'),
            };
            let (lo, hi) = if cb.is_some() { (2, 4) } else { (2, 6) };
            let mut out = vec![];
            for run in text.split(|c: char| !good(c)).filter(|r| !r.is_empty()) {
                let ch: Vec<char> = run.chars().collect();
                let mut i = 0;
                while i < ch.len() {
                    // deterministic piece lengths from the position
                    let n = lo + (i * 7 + ch.len()) % (hi - lo + 1);
                    let piece: String = ch[i..(i + n).min(ch.len())].iter().collect();
                    if piece.chars().count() >= lo {
                        out.push(piece);
                    }
                    i += n;
                }
            }
            out
        }
        _ => text.split_whitespace().filter(|w| ok(w)).map(|w| w.to_string()).collect(),
    }
}

/// A multilingual held-out case.
#[derive(Debug, Clone, PartialEq)]
pub struct LangCase {
    /// Pack id of the text ("mix-ru" etc. for mixed traffic).
    pub lang: String,
    pub snr_db: Option<f32>,
    pub jitter: f32,
    pub wpm: f32,
    /// Text as sent: `(pack id, words)` segments.
    pub parts: Vec<(String, String)>,
    pub seed: u64,
    /// American Morse timing (English text).
    pub american: bool,
}

pub const LANG_SNRS: [Option<f32>; 3] = [None, Some(12.0), Some(6.0)];
pub const LANG_WPMS: [f32; 3] = [15.0, 20.0, 30.0];
pub const LANG_SEED: u64 = 20_261_207;

/// `n` consecutive words from a random place of the held-out words.
pub fn pick_words(words: &[String], rng: &mut StdRng, n: usize) -> String {
    let s = rng.random_range(0..words.len().max(1));
    (0..n).map(|i| words[(s + i) % words.len()].clone()).collect::<Vec<_>>().join(" ")
}

impl LangCase {
    pub fn snr_tag(&self) -> String {
        self.snr_db.map_or("clean".into(), |x| format!("{x}"))
    }

    /// Render at 8 kHz with 0.5 s of lead and tail.
    pub fn render(&self, packs: &[&Pack]) -> Pcm {
        let t = TimingParams { wpm: self.wpm, jitter: self.jitter, seed: self.seed, ..Default::default() };
        let spans = if self.american {
            american_timeline(&self.parts[0].1, &t).expect("American text")
        } else {
            let mut els = vec![];
            for (i, (id, text)) in self.parts.iter().enumerate() {
                let p = packs.iter().find(|p| p.id == *id).expect("pack of a part");
                if i > 0 {
                    els.push(morse_core::Element::Gap7);
                }
                els.extend(encode_with(text, &p.table, p.codebook.as_ref(), false).expect("held-out text encodes"));
            }
            timeline(&els, &t).expect("valid timing")
        };
        let ch = ChannelParams { snr_db: self.snr_db, seed: self.seed ^ 0x9e37_79b9, ..Default::default() };
        Pcm { sr: 8000, samples: render_audio(&spans, &ToneParams::default(), &ch, 8000, 0.5).expect("render") }
    }

    /// The text the decoder should output.
    pub fn reference(&self, packs: &[&Pack]) -> String {
        if self.american {
            return self.parts[0].1.to_uppercase();
        }
        self.parts.iter().map(|(id, text)| reference(packs.iter().find(|p| p.id == *id).expect("pack"), text)).collect::<Vec<_>>().join(" ")
    }
}

/// Cases for one language: SNR x jitter {0, 0.1} x WPM x `repeats`, 8-12
/// held-out words each.
pub fn lang_cases(lang: &str, words: &[String], repeats: usize) -> Vec<LangCase> {
    let mut out = vec![];
    let mut rng = StdRng::seed_from_u64(LANG_SEED ^ lang.bytes().fold(0u64, |h, b| h.wrapping_mul(131).wrapping_add(b as u64)));
    for snr_db in LANG_SNRS {
        for jitter in [0.0, 0.1] {
            for wpm in LANG_WPMS {
                for _ in 0..repeats {
                    let n = rng.random_range(8..=12);
                    let text = pick_words(words, &mut rng, n);
                    out.push(LangCase { lang: lang.into(), snr_db, jitter, wpm, parts: vec![(lang.into(), text)], seed: rng.random(), american: false });
                }
            }
        }
    }
    out
}

/// The table of a pack spec.
pub fn spec_table(s: &PackSpec) -> CodeTable {
    CodeTable::builtin(s.table).expect("built-in table")
}
