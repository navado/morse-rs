//! Build language packs (`packs/<id>.mpk`) from the corpora that
//! `scripts/fetch-corpora.sh` downloads into `data/lm/`.
//!
//! build-pack --corpora data/lm --out packs [--only ru,el] [--unihan data/lm/raw/unihan/Unihan_OtherMappings.txt]
//!
//! Only the first 90 % of each corpus trains the model (`split_corpus`);
//! the rest is the held-out test text. The test corpus `datasets/corpus`
//! is refused.

use std::collections::HashMap;
use std::path::PathBuf;

use anyhow::{bail, Context, Result};
use clap::Parser;
use morse_core::Codebook;
use morse_decoder::{NgramLm, Pack, MAX_PACK_BYTES};
use morse_eval::{spec_table, split_corpus, PACK_SPECS};

#[derive(Parser)]
struct Args {
    #[arg(long, default_value = "data/lm")]
    corpora: PathBuf,
    #[arg(long, default_value = "packs")]
    out: PathBuf,
    /// Comma-separated pack ids (default: every pack whose corpus exists).
    #[arg(long)]
    only: Option<String>,
    /// Unihan_OtherMappings.txt (kMainlandTelegraph) for the `zh` pack.
    #[arg(long, default_value = "data/lm/raw/unihan/Unihan_OtherMappings.txt")]
    unihan: PathBuf,
    /// Most training characters read per corpus.
    #[arg(long, default_value_t = 6_000_000)]
    max_chars: usize,
}

fn unihan_codebook(path: &PathBuf) -> Result<Codebook> {
    let t = std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    let mut pairs = vec![];
    for line in t.lines() {
        let mut f = line.split('\t');
        let (Some(cp), Some("kMainlandTelegraph"), Some(v)) = (f.next(), f.next(), f.next()) else { continue };
        let Some(c) = cp.strip_prefix("U+").and_then(|h| u32::from_str_radix(h, 16).ok()).and_then(char::from_u32) else { continue };
        for code in v.split_whitespace() {
            if let Ok(k) = code.parse::<u16>() {
                pairs.push((k, c));
            }
        }
    }
    pairs.sort();
    Ok(Codebook::new(pairs))
}

fn main() -> Result<()> {
    let a = Args::parse();
    std::fs::create_dir_all(&a.out)?;
    let only: Option<Vec<&str>> = a.only.as_deref().map(|s| s.split(',').collect());
    for s in PACK_SPECS {
        if only.as_ref().is_some_and(|o| !o.contains(&s.id)) {
            continue;
        }
        let path = a.corpora.join(format!("{}.txt", s.lang));
        if path.to_string_lossy().contains("datasets/corpus") {
            bail!("{} is the test corpus", path.display());
        }
        let Ok(text) = std::fs::read_to_string(&path) else {
            eprintln!("{}: no corpus at {}, skipped", s.id, path.display());
            continue;
        };
        let (train, _heldout) = split_corpus(&text);
        let mut end = train.len().min(a.max_chars * 3);
        while !train.is_char_boundary(end) {
            end -= 1;
        }
        let train = &train[..end];
        let table = spec_table(s);
        let codebook = if s.table == "ctc" { Some(unihan_codebook(&a.unihan)?) } else { None };
        let digits;
        let lm_text: &str = match &codebook {
            Some(cb) => {
                digits = train.split_whitespace().map(|w| cb.to_digits(w)).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
                &digits
            }
            None => train,
        };
        // syllable frequencies for SKATS composition
        let mut words: Vec<(String, f32)> = vec![];
        if s.table == "skats" {
            let mut f: HashMap<char, f64> = HashMap::new();
            for c in train.chars().filter(|c| ('\u{AC00}'..='\u{D7A3}').contains(c)) {
                *f.entry(c).or_default() += 1.0;
            }
            let total: f64 = f.values().sum();
            let mut v: Vec<(char, f64)> = f.into_iter().filter(|x| x.1 >= 2.0).collect();
            v.sort_by(|x, y| y.1.total_cmp(&x.1).then(x.0.cmp(&y.0)));
            v.truncate(3000);
            words = v.into_iter().map(|(c, n)| (c.to_string(), (n / total).ln() as f32)).collect();
        }
        let notes = format!("table {}; trained on the first 90 % of data/lm/{}.txt (sources: packs/SOURCES.md)", s.table, s.lang);
        let mut bytes = vec![];
        for min_count in [1.0, 2.0, 3.0, 5.0, 8.0] {
            let lm = NgramLm::train(&table, &[(lm_text, 1.0)], min_count);
            let p = Pack::new(s.id, s.name, s.lang, &notes, table.clone(), Some(lm), words.clone(), codebook.clone());
            bytes = p.to_bytes();
            if bytes.len() <= MAX_PACK_BYTES {
                println!("{}: {} training chars, min count {min_count}, {} bytes", s.id, lm_text.chars().count(), bytes.len());
                break;
            }
        }
        if bytes.len() > MAX_PACK_BYTES {
            bail!("{}: pack over the size limit", s.id);
        }
        Pack::from_bytes(&bytes).context("pack reads back")?;
        std::fs::write(a.out.join(format!("{}.mpk", s.id)), &bytes)?;
    }
    Ok(())
}
