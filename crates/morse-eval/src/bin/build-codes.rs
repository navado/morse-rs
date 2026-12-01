//! Build the code packs from their TOML sources (`packs/src/*.toml`) into
//! the `MCP1` format the decoder compiles in (`crates/morse-decoder/assets/codes/`).
//!
//! build-codes [--src packs/src] [--out crates/morse-decoder/assets/codes]
//!
//! Every token must be sendable in the pack's alphabet; every pattern must
//! compile; packs round-trip through the format before they are written.

use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::{bail, Context, Result};
use clap::Parser;
use morse_core::CodeTable;
use morse_decoder::{CodePack, CodePattern, CodeToken, PrefixRange, PAT_CALLSIGN, PAT_CUT, PAT_NEED_DIGIT};
use serde::Deserialize;

#[derive(Parser)]
struct Args {
    #[arg(long, default_value = "packs/src")]
    src: PathBuf,
    #[arg(long, default_value = "crates/morse-decoder/assets/codes")]
    out: PathBuf,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Src {
    id: String,
    name: String,
    locale: String,
    alphabet: String,
    notes: String,
    /// Default kind of the tokens.
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    token: Vec<SrcToken>,
    #[serde(default)]
    pattern: Vec<SrcPattern>,
    #[serde(default)]
    itu: Option<String>,
    #[serde(default)]
    amateur: Option<String>,
    #[serde(default)]
    derive: Option<Derive>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SrcToken {
    text: String,
    #[serde(default)]
    kind: Option<String>,
    meaning: String,
    #[serde(default)]
    question: Option<String>,
    #[serde(default)]
    boost: Option<f32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SrcPattern {
    name: String,
    kind: String,
    meaning: String,
    expr: String,
    #[serde(default)]
    flags: Vec<String>,
    #[serde(default)]
    boost: Option<f32>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Derive {
    /// Source pack id whose tokens are transliterated.
    from: String,
    /// Code table to transliterate into (through the shared Morse codes).
    table: String,
}

fn tokens_of(s: &Src) -> Result<Vec<CodeToken>> {
    let mut out = vec![];
    for t in &s.token {
        let kind = t.kind.clone().or_else(|| s.kind.clone()).with_context(|| format!("{}: token {} has no kind", s.id, t.text))?;
        let boost = t.boost.unwrap_or(1.0);
        out.push(CodeToken { text: t.text.clone(), kind: kind.clone(), meaning: t.meaning.clone(), boost });
        if let Some(q) = &t.question {
            let qk = if kind == "q-code" { "q-question".to_string() } else { kind };
            out.push(CodeToken { text: format!("{}?", t.text), kind: qk, meaning: q.clone(), boost });
        }
    }
    Ok(out)
}

/// Text sent as ITU Latin, re-read in `table`.
fn transliterate(text: &str, table: &CodeTable) -> Option<String> {
    text.chars().map(|c| morse_core::itu_code(c).and_then(|code| table.decode(code))).collect()
}

fn sendable(text: &str, table: &CodeTable) -> bool {
    if let Some(p) = text.strip_prefix('<').and_then(|t| t.strip_suffix('>')) {
        return morse_core::prosign_code(p).is_some();
    }
    text.chars().all(|c| table.code_of(&c.to_string()).is_some() || (table.id == "itu" && morse_core::itu_code(c).is_some()))
}

fn ranges(s: &Src) -> Result<Vec<PrefixRange>> {
    let mut out = vec![];
    for line in s.itu.as_deref().unwrap_or("").lines().map(str::trim).filter(|l| !l.is_empty()) {
        let (series, country) = line.split_once(' ').with_context(|| format!("bad itu line {line:?}"))?;
        let (from, to) = series.split_once('-').unwrap_or((series, series));
        if from.len() != to.len() || from > to {
            bail!("bad series {series:?}");
        }
        out.push(PrefixRange { from: from.into(), to: to.into(), country: country.trim().into() });
    }
    for line in s.amateur.as_deref().unwrap_or("").lines().map(str::trim).filter(|l| !l.is_empty()) {
        let (p, country) = line.split_once(' ').with_context(|| format!("bad amateur line {line:?}"))?;
        out.push(PrefixRange { from: p.into(), to: String::new(), country: country.trim().into() });
    }
    Ok(out)
}

fn main() -> Result<()> {
    let a = Args::parse();
    let mut srcs: BTreeMap<String, Src> = BTreeMap::new();
    let mut files: Vec<PathBuf> = std::fs::read_dir(&a.src)?.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "toml")).collect();
    files.sort();
    for f in files {
        let s: Src = toml::from_str(&std::fs::read_to_string(&f)?).with_context(|| format!("parse {}", f.display()))?;
        srcs.insert(s.id.clone(), s);
    }
    std::fs::create_dir_all(&a.out)?;
    for s in srcs.values() {
        let alpha = CodeTable::builtin(&s.alphabet).with_context(|| format!("{}: unknown alphabet {}", s.id, s.alphabet))?;
        let mut tokens = tokens_of(s)?;
        if let Some(d) = &s.derive {
            let from = srcs.get(&d.from).with_context(|| format!("{}: derive from unknown pack {}", s.id, d.from))?;
            let table = CodeTable::builtin(&d.table).with_context(|| format!("unknown table {}", d.table))?;
            for t in tokens_of(from)? {
                let text = transliterate(&t.text, &table).with_context(|| format!("{}: cannot transliterate {}", s.id, t.text))?;
                tokens.push(CodeToken { text, meaning: format!("{} ({})", t.meaning, t.text), ..t });
            }
        }
        for t in &tokens {
            if !sendable(&t.text, &alpha) {
                bail!("{}: token {:?} cannot be sent in {}", s.id, t.text, s.alphabet);
            }
        }
        let mut patterns = vec![];
        for p in &s.pattern {
            let mut flags = 0u8;
            for f in &p.flags {
                flags |= match f.as_str() {
                    "digit" => PAT_NEED_DIGIT,
                    "callsign" => PAT_CALLSIGN,
                    "cut" => PAT_CUT,
                    other => bail!("{}: unknown pattern flag {other}", s.id),
                };
            }
            patterns.push(CodePattern::new(&p.name, &p.kind, &p.meaning, &p.expr, flags, p.boost.unwrap_or(1.0))?);
        }
        let pack = CodePack {
            id: s.id.clone(),
            name: s.name.clone(),
            locale: s.locale.clone(),
            alphabet: s.alphabet.clone(),
            notes: s.notes.clone(),
            tokens,
            patterns,
            prefixes: ranges(s)?,
        };
        let bytes = pack.to_bytes();
        let back = CodePack::from_bytes(&bytes)?;
        if back.tokens.len() != pack.tokens.len() || back.prefixes != pack.prefixes {
            bail!("{}: round trip differs", s.id);
        }
        let path = a.out.join(format!("{}.mcp", s.id));
        std::fs::write(&path, &bytes)?;
        println!(
            "{:<9} {:>4} tokens {:>2} patterns {:>3} prefixes {:>6} bytes -> {}",
            s.id,
            pack.tokens.len(),
            pack.patterns.len(),
            pack.prefixes.len(),
            bytes.len(),
            path.display()
        );
    }
    Ok(())
}
