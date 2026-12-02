//! Multilingual held-out evaluation (M7): CER per language at clean / 12 /
//! 6 dB, alphabet identification, mixed traffic and American Morse.
//!
//! morse-langs --packs packs --out out/m7-langs.md [--repeats 2] [--switch-penalty 6]
//!
//! Texts come from the held-out 10 % of each pack's corpus (never trained
//! on); the English and American cases use `HELDOUT_EN`. Modes:
//! - `locked`: only the language's pack is active (alphabet known);
//! - `auto`: the built-in `en` and the language's pack;
//! - `all`: every loaded pack (alphabet ID among all tables).

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::Parser;
use morse_decoder::{decode_american, decode_pcm, find_pack, pack, ActivePacks, DecodeResult, DecoderConfig, Pack};
use morse_eval::{cer, lang_cases, load_packs, pick_words, split_corpus, usable_words, LangCase, HELDOUT_EN, LANG_SEED, LANG_SNRS, LANG_WPMS};
use rand::rngs::StdRng;
use rand::{RngExt, SeedableRng};

#[derive(Parser)]
struct Args {
    #[arg(long, default_value = "packs")]
    packs: PathBuf,
    #[arg(long, default_value = "data/lm")]
    corpora: PathBuf,
    #[arg(long)]
    out: PathBuf,
    /// Cases per (SNR, jitter, WPM) cell and language.
    #[arg(long, default_value_t = 2)]
    repeats: usize,
    #[arg(long)]
    switch_penalty: Option<f32>,
    /// Comma-separated languages (default: every loaded pack).
    #[arg(long)]
    only: Option<String>,
    /// Skip the `all` mode (slow with many packs).
    #[arg(long)]
    no_all: bool,
    /// Seed offset (tuning runs use a different one than the report).
    #[arg(long, default_value_t = 0)]
    seed: u64,
    /// Write a small held-out text set (12 texts per language, from the
    /// held-out 10 %) for the acceptance test, and stop.
    #[arg(long)]
    write_dataset: Option<PathBuf>,
}

fn par_map<T: Sync, R: Send>(xs: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let k = std::thread::available_parallelism().map_or(4, |n| n.get());
    let chunk = xs.len().div_ceil(k).max(1);
    std::thread::scope(|s| {
        let hs: Vec<_> = xs.chunks(chunk).map(|c| s.spawn(|| c.iter().map(&f).collect::<Vec<R>>())).collect();
        hs.into_iter().flat_map(|h| h.join().expect("worker")).collect()
    })
}

/// The alphabet sequence of a result: segments merged by alphabet.
fn alpha_seq(r: &DecodeResult) -> Vec<String> {
    let mut v: Vec<String> = vec![];
    for s in &r.segments {
        if v.last() != Some(&s.alphabet) {
            v.push(s.alphabet.clone());
        }
    }
    v
}

/// The alphabet holding most characters.
fn main_alpha(r: &DecodeResult) -> String {
    let mut n: BTreeMap<&str, usize> = BTreeMap::new();
    for s in &r.segments {
        *n.entry(&s.alphabet).or_default() += s.text.chars().filter(|c| !c.is_whitespace()).count();
    }
    n.into_iter().max_by_key(|x| x.1).map_or("en".into(), |x| x.0.to_string())
}

#[derive(Default, Clone)]
struct Acc {
    n: usize,
    cer: f64,
    id_ok: usize,
}

fn main() -> Result<()> {
    let a = Args::parse();
    let loaded = load_packs(&a.packs);
    anyhow::ensure!(!loaded.is_empty(), "no packs in {}", a.packs.display());
    let langs: Vec<String> = match &a.only {
        Some(o) => o.split(',').map(String::from).collect(),
        None => loaded.clone(),
    };
    let packs: Vec<&'static Pack> = std::iter::once(pack(0)).chain(loaded.iter().map(|id| pack(find_pack(id).expect("loaded")))).collect();
    let mut cfg0 = DecoderConfig::default();
    if let Some(p) = a.switch_penalty {
        cfg0.switch_penalty = p;
    }
    let mut all_ids = vec!["en".to_string()];
    all_ids.extend(loaded.iter().cloned());
    let modes: Vec<&str> = if a.no_all { vec!["locked", "auto"] } else { vec!["locked", "auto", "all"] };

    // the held-out texts come from the cleaned corpora (not in git)
    anyhow::ensure!(
        a.corpora.is_dir(),
        "corpus directory {} not found: morse-langs draws its held-out texts from the cleaned corpora. Run `bash scripts/fetch-corpora.sh` (writes data/lm) or pass --corpora DIR",
        a.corpora.display()
    );
    let corpus = |lang: &str| -> Result<String> {
        let path = a.corpora.join(format!("{lang}.txt"));
        std::fs::read_to_string(&path).with_context(|| format!("corpus {} missing or unreadable (scripts/fetch-corpora.sh writes data/lm)", path.display()))
    };

    // cases per language
    let mut cases: Vec<LangCase> = vec![];
    for l in &langs {
        let p = packs.iter().find(|p| p.id == *l).with_context(|| format!("pack {l} not loaded"))?;
        let text = corpus(&p.lang)?;
        let (_, held) = split_corpus(&text);
        let words = usable_words(p, held);
        anyhow::ensure!(words.len() > 100, "{l}: only {} usable held-out words", words.len());
        let mut c = lang_cases(l, &words, a.repeats);
        for x in &mut c {
            x.seed ^= a.seed;
        }
        cases.extend(c);
    }
    if let Some(path) = &a.write_dataset {
        let mut m = serde_json::Map::new();
        for l in &langs {
            let p = packs.iter().find(|p| p.id == *l).expect("pack");
            let text = corpus(&p.lang)?;
            let words = usable_words(p, split_corpus(&text).1);
            let mut r = StdRng::seed_from_u64(LANG_SEED ^ 0xda7a ^ l.len() as u64);
            let texts: Vec<String> = (0..12)
                .map(|_| {
                    let n = r.random_range(8..=12);
                    pick_words(&words, &mut r, n)
                })
                .collect();
            m.insert(l.clone(), texts.into());
        }
        let doc = serde_json::json!({
            "about": "M7 acceptance texts: word runs from the held-out last 10 % of each pack's corpus (never trained on); sources and licences in packs/SOURCES.md",
            "texts": m,
        });
        std::fs::write(path, serde_json::to_string_pretty(&doc)?)?;
        println!("{} languages -> {}", langs.len(), path.display());
        return Ok(());
    }
    // mixed traffic: Latin call signs inside Cyrillic text; Wabun with shifts
    let mut rng = StdRng::seed_from_u64(LANG_SEED ^ 0x5eed ^ a.seed);
    let mut mixed: Vec<LangCase> = vec![];
    let calls = ["UA3ABC", "RV9DX", "DL1XYZ", "R7AA", "UA0LCZ", "RK3DZ", "JA1QRT", "SM5XYZ"];
    let has = |id: &str| packs.iter().any(|p| p.id == id);
    for snr_db in LANG_SNRS {
        for wpm in LANG_WPMS {
            for _ in 0..a.repeats.max(1) * 2 {
                if has("ru") {
                    let held = corpus("ru")?;
                    let w = usable_words(packs.iter().find(|p| p.id == "ru").expect("ru"), split_corpus(&held).1);
                    let (n1, n2) = (rng.random_range(3..=6), rng.random_range(3..=6));
                    let parts = vec![
                        ("ru".into(), pick_words(&w, &mut rng, n1)),
                        ("en".into(), format!("DE {}", calls[rng.random_range(0..calls.len())])),
                        ("ru".into(), pick_words(&w, &mut rng, n2)),
                    ];
                    mixed.push(LangCase { lang: "mix-ru".into(), snr_db, jitter: 0.0, wpm, parts, seed: rng.random(), american: false });
                }
                if has("ja") {
                    let held = corpus("ja")?;
                    let w = usable_words(packs.iter().find(|p| p.id == "ja").expect("ja"), split_corpus(&held).1);
                    let n = rng.random_range(4..=8);
                    let call = calls[rng.random_range(0..calls.len())];
                    let parts =
                        vec![("en".into(), format!("CQ DE {call}")), ("ja".into(), format!("<DO> {} <SN>", pick_words(&w, &mut rng, n))), ("en".into(), format!("{call} K"))];
                    mixed.push(LangCase { lang: "mix-ja".into(), snr_db, jitter: 0.0, wpm, parts, seed: rng.random(), american: false });
                }
                // American Morse, English held-out text
                let ew: Vec<String> = HELDOUT_EN.split_whitespace().map(|w| w.trim_matches(|c: char| !c.is_ascii_alphanumeric()).to_string()).filter(|w| !w.is_empty()).collect();
                let n = rng.random_range(6..=10);
                let jitter = [0.0, 0.1][mixed.len() % 2];
                mixed.push(LangCase { lang: "american".into(), snr_db, jitter, wpm, parts: vec![("en".into(), pick_words(&ew, &mut rng, n))], seed: rng.random(), american: true });
            }
        }
    }

    let mut md = String::from("# M7 multilingual held-out evaluation\n\n");
    let mut json = serde_json::Map::new();
    let mut acc: BTreeMap<(String, String, String), Acc> = BTreeMap::new();
    let mut examples: BTreeMap<String, (String, String)> = BTreeMap::new();
    for mode in &modes {
        let res: Vec<(f64, bool, String)> = par_map(&cases, |c: &LangCase| {
            let ids: Vec<String> = match *mode {
                "locked" => vec![c.lang.clone()],
                "auto" => vec!["en".into(), c.lang.clone()],
                _ => all_ids.clone(),
            };
            let cfg = DecoderConfig { packs: ActivePacks::from_ids(&ids).expect("packs"), ..cfg0 };
            let pcm = c.render(&packs);
            let r = decode_pcm(&pcm, &cfg);
            let want = c.reference(&packs);
            (cer(&want, &r.text), main_alpha(&r) == c.lang, r.text)
        });
        for (c, (e, ok, text)) in cases.iter().zip(res) {
            for snr in [c.snr_tag(), "all".into()] {
                let x = acc.entry((c.lang.clone(), mode.to_string(), snr)).or_default();
                x.n += 1;
                x.cer += e;
                x.id_ok += ok as usize;
            }
            if *mode == "locked" && c.snr_db == Some(12.0) && e > 0.0 {
                examples.entry(c.lang.clone()).or_insert((c.reference(&packs), text));
            }
        }
        println!("{mode}: done");
    }
    md.push_str("## Per language\n\nCER % (alphabet-ID accuracy % in brackets: share of cases whose main alphabet is the language's). `locked`: the language's pack alone; `auto`: built-in en + the pack; `all`: every pack.\n\n");
    md.push_str("| lang | mode | clean | 12 dB | 6 dB | all |\n|---|---|---|---|---|---|\n");
    for l in &langs {
        for mode in &modes {
            let cell = |s: &str| {
                acc.get(&(l.clone(), mode.to_string(), s.to_string())).map_or("-".into(), |x| {
                    if *mode == "locked" {
                        format!("{:.2}", 100.0 * x.cer / x.n as f64)
                    } else {
                        format!("{:.2} ({:.0})", 100.0 * x.cer / x.n as f64, 100.0 * x.id_ok as f64 / x.n as f64)
                    }
                })
            };
            writeln!(md, "| {l} | {mode} | {} | {} | {} | {} |", cell("clean"), cell("12"), cell("6"), cell("all"))?;
        }
    }
    let rows: Vec<serde_json::Value> = acc
        .iter()
        .map(|((l, m, s), x)| serde_json::json!({"lang": l, "mode": m, "snr": s, "n": x.n, "cer": x.cer / x.n as f64, "alphabet_id": x.id_ok as f64 / x.n as f64}))
        .collect();
    json.insert("languages".into(), rows.into());

    // mixed traffic and American: auto with en + the pack (American: its own path)
    let res: Vec<(f64, bool, String)> = par_map(&mixed, |c: &LangCase| {
        let pcm = c.render(&packs);
        let want = c.reference(&packs);
        if c.american {
            let r = decode_american(&pcm, &cfg0);
            return (cer(&want, &r.text), true, r.text);
        }
        let ids: Vec<String> = vec!["en".into(), c.parts.iter().map(|p| p.0.clone()).find(|x| x != "en").expect("other")];
        let cfg = DecoderConfig { packs: ActivePacks::from_ids(&ids).expect("packs"), ..cfg0 };
        let r = decode_pcm(&pcm, &cfg);
        let mut want_seq: Vec<String> = vec![];
        for (id, _) in &c.parts {
            if want_seq.last() != Some(id) {
                want_seq.push(id.clone());
            }
        }
        (cer(&want, &r.text), alpha_seq(&r) == want_seq, r.text)
    });
    let mut macc: BTreeMap<(String, String), Acc> = BTreeMap::new();
    for (c, (e, ok, text)) in mixed.iter().zip(&res) {
        for snr in [c.snr_tag(), "all".into()] {
            let x = macc.entry((c.lang.clone(), snr)).or_default();
            x.n += 1;
            x.cer += e;
            x.id_ok += *ok as usize;
        }
        if c.snr_db == Some(12.0) && *e > 0.0 {
            examples.entry(c.lang.clone()).or_insert((c.reference(&packs), text.clone()));
        }
    }
    md.push_str("\n## Mixed traffic and American Morse\n\nCER % (segment-sequence accuracy % in brackets: the decoded alphabet sequence equals the sent one, e.g. ru, en, ru). `mix-ru`: Russian text with `DE <Latin call>` inside; `mix-ja`: `CQ DE <call>`, `<DO>` kana `<SN>`, `<call> K`; packs en + the language. `american`: English held-out text in American Morse timing (jitter 0 and 0.1), decoded by `decode_american`.\n\n| case | clean | 12 dB | 6 dB | all |\n|---|---|---|---|---|\n");
    let kinds: Vec<String> = macc.keys().map(|k| k.0.clone()).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
    for k in &kinds {
        let cell =
            |s: &str| macc.get(&(k.clone(), s.to_string())).map_or("-".into(), |x| format!("{:.2} ({:.0})", 100.0 * x.cer / x.n as f64, 100.0 * x.id_ok as f64 / x.n as f64));
        writeln!(md, "| {k} | {} | {} | {} | {} |", cell("clean"), cell("12"), cell("6"), cell("all"))?;
    }
    let rows: Vec<serde_json::Value> =
        macc.iter().map(|((l, s), x)| serde_json::json!({"case": l, "snr": s, "n": x.n, "cer": x.cer / x.n as f64, "segments_ok": x.id_ok as f64 / x.n as f64})).collect();
    json.insert("mixed".into(), rows.into());
    md.push_str("\n## Examples (first error at 12 dB)\n\n");
    for (k, (w, g)) in &examples {
        writeln!(md, "- {k}: want `{w}`\n  got  `{g}`")?;
    }
    std::fs::write(&a.out, &md)?;
    std::fs::write(a.out.with_extension("json"), serde_json::to_string_pretty(&json)?)?;
    print!("{md}");
    Ok(())
}
