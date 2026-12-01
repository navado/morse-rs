//! Held-out synthetic evaluation and the non-Morse (noise) set.
//!
//! morse-heldout --out out/heldout-m4.md [--no-lattice] [--lm-weight W] [--set synth|noise|all] [--config JSON]
//!
//! Tune on this set, not on M1; check on M1 and on real recordings.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::PathBuf;

use anyhow::Result;
use clap::Parser;
use morse_decoder::{decode_channels, decode_pcm, ChannelMode, DecoderConfig, StreamConfig, StreamDecoder};
use morse_eval::{cer, chars_per_min, heldout_cases, heldout_cases_seeded, noise_pcm, wer, HeldoutCase, NOISE_KINDS};
use serde::Serialize;

#[derive(Parser)]
struct Args {
    /// Markdown report; a .json with per-cell numbers is written next to it.
    #[arg(long)]
    out: PathBuf,
    /// Character prior weight (default: the decoder's).
    #[arg(long)]
    lm_weight: Option<f32>,
    /// Read elements with fixed thresholds instead of the lattice.
    #[arg(long)]
    no_lattice: bool,
    /// Which set: synth, noise or all.
    #[arg(long, default_value = "all")]
    set: String,
    /// Decode the synthetic set with the streaming decoder (10 ms chunks)
    /// instead of the batch decoder.
    #[arg(long)]
    stream: bool,
    /// Soft detector on (1) or off (0); default: the decoder's.
    #[arg(long)]
    soft: Option<u8>,
    /// Soft evidence flips in the lattice on (1) or off (0).
    #[arg(long)]
    flips: Option<u8>,
    /// Base cost of a flip, nats.
    #[arg(long)]
    flip_base: Option<f32>,
    /// Code packs, comma-separated (`ham` = ham-q,ham-abbr,callsign,contest;
    /// `none` = off); default: the decoder's.
    #[arg(long, value_delimiter = ',')]
    codes: Option<Vec<String>>,
    /// Bonus per complete code token, nats.
    #[arg(long)]
    code_weight: Option<f32>,
    /// Draw the synthetic set with this seed instead of the report seed
    /// (tuning).
    #[arg(long)]
    seed: Option<u64>,
    /// Seconds per noise clip (5 clips per kind).
    #[arg(long, default_value_t = 60.0)]
    noise_secs: f64,
    /// Decoder settings as JSON over the defaults (applied before the
    /// flags above), e.g. `{"neural": true}`.
    #[arg(long)]
    config: Option<String>,
}

#[derive(Serialize, Default, Clone)]
struct Cell {
    n: usize,
    cer: f64,
    wer: f64,
}

#[derive(Serialize)]
struct NoiseRow {
    kind: String,
    mode: String,
    chars_per_min: f64,
    example: String,
}

fn par_map<T: Sync, R: Send>(xs: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let k = std::thread::available_parallelism().map_or(4, |n| n.get());
    let chunk = xs.len().div_ceil(k).max(1);
    std::thread::scope(|s| {
        let hs: Vec<_> = xs.chunks(chunk).map(|c| s.spawn(|| c.iter().map(&f).collect::<Vec<R>>())).collect();
        hs.into_iter().flat_map(|h| h.join().expect("worker")).collect()
    })
}

fn stream_text(pcm: &morse_decoder::Pcm, cfg: DecoderConfig) -> String {
    let mut d = StreamDecoder::new(pcm.sr, StreamConfig { decoder: cfg, ..Default::default() });
    for c in pcm.samples.chunks(160) {
        d.push(c);
        let _ = d.poll();
    }
    let _ = d.flush();
    d.final_text().trim().to_string()
}

fn main() -> Result<()> {
    let a = Args::parse();
    let mut cfg: DecoderConfig = match &a.config {
        Some(j) => serde_json::from_str(j)?,
        None => DecoderConfig::default(),
    };
    if let Some(c) = &a.codes {
        cfg.codes = morse_decoder::ActiveCodes::from_ids(c).map_err(anyhow::Error::msg)?;
    }
    if let Some(w) = a.code_weight {
        cfg.code_weight = w;
    }
    if let Some(w) = a.lm_weight {
        cfg.lm_weight = w;
    }
    cfg.lattice = !a.no_lattice;
    if let Some(v) = a.soft {
        cfg.soft = v != 0;
    }
    if let Some(v) = a.flips {
        cfg.soft_flips = v != 0;
    }
    if let Some(v) = a.flip_base {
        cfg.flip_base = v;
    }
    let mut name = if cfg.lattice { format!("lattice, lm_weight {}", cfg.lm_weight) } else { "thresholds".to_string() };
    if a.stream {
        name.push_str(", streaming");
    }
    if cfg.soft {
        name.push_str(", soft detector");
    }
    if cfg.soft_flips {
        name.push_str(&format!(", soft flips (base {})", cfg.flip_base));
    }
    if cfg.neural {
        name.push_str(", neural S2 (M12)");
    }
    if !cfg.codes.is_empty() {
        let ids: Vec<String> = cfg.codes.packs().iter().map(|p| p.id.clone()).collect();
        name.push_str(&format!(", codes {} (weight {})", ids.join(","), cfg.code_weight));
    }
    let mut md = format!("# Held-out evaluation: {name}\n\n");
    let mut json = serde_json::Map::new();

    if a.set == "synth" || a.set == "all" {
        let cases = a.seed.map_or_else(heldout_cases, heldout_cases_seeded);
        let res: Vec<(f64, f64)> = par_map(&cases, |c: &HeldoutCase| {
            let pcm = c.render();
            let got = if a.stream { stream_text(&pcm, cfg) } else { decode_pcm(&pcm, &cfg).text };
            (cer(&c.text, &got), wer(&c.text, &got))
        });
        let mut cells: BTreeMap<String, Cell> = BTreeMap::new();
        let mut add = |k: String, (c, w): (f64, f64)| {
            let e = cells.entry(k).or_default();
            e.n += 1;
            e.cer += c;
            e.wer += w;
        };
        for (c, r) in cases.iter().zip(&res) {
            let band = match c.snr_db {
                Some(s) if s < 3.0 => "0dB",
                _ => ">=3dB",
            };
            add(format!("cell {} snr={} jitter={}", c.kind, c.snr_tag(), c.jitter), *r);
            add(format!("band {band} {}", c.kind), *r);
            add(format!("band {band} all"), *r);
            if band == ">=3dB" {
                add(format!("jitter {} >=3dB", c.jitter), *r);
            }
        }
        for e in cells.values_mut() {
            e.cer /= e.n as f64;
            e.wer /= e.n as f64;
        }
        let all = res.iter().fold((0.0, 0.0), |s, r| (s.0 + r.0, s.1 + r.1));
        let n = res.len() as f64;
        writeln!(md, "{} cases (texts, seed and repeats separate from M1); mean CER {:.2} %, mean WER {:.2} %.\n", res.len(), 100.0 * all.0 / n, 100.0 * all.1 / n)?;
        md.push_str("| group | n | CER % | WER % |\n|---|---|---|---|\n");
        for (k, e) in cells.iter().filter(|(k, _)| !k.starts_with("cell")) {
            writeln!(md, "| {k} | {} | {:.2} | {:.2} |", e.n, 100.0 * e.cer, 100.0 * e.wer)?;
        }
        md.push_str("\n| kind | SNR dB | jitter | n | CER % | WER % |\n|---|---|---|---|---|---|\n");
        for (k, e) in cells.iter().filter(|(k, _)| k.starts_with("cell")) {
            let p: Vec<&str> = k.split(' ').collect();
            writeln!(md, "| {} | {} | {} | {} | {:.2} | {:.2} |", p[1], &p[2][4..], &p[3][7..], e.n, 100.0 * e.cer, 100.0 * e.wer)?;
        }
        json.insert("overall_cer".into(), (all.0 / n).into());
        json.insert("cells".into(), serde_json::to_value(&cells)?);
        println!("held-out: {} cases, mean CER {:.2} %", res.len(), 100.0 * all.0 / n);
    }

    if a.set == "noise" || a.set == "all" {
        let secs = a.noise_secs;
        let clips: Vec<(&str, u64)> = NOISE_KINDS.iter().flat_map(|k| (0..5u64).map(move |s| (*k, 1000 + s))).collect();
        type Mode = (&'static str, fn(&morse_decoder::Pcm, DecoderConfig) -> String);
        let modes: [Mode; 3] = [
            ("batch", |p, c| decode_pcm(p, &c).text),
            ("channels all", |p, c| decode_channels(p, &c, ChannelMode::All).into_iter().map(|(_, r)| r.text).filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" | ")),
            ("stream", stream_text),
        ];
        let texts: Vec<Vec<String>> = par_map(&clips, |(k, s)| {
            let pcm = noise_pcm(k, *s, secs);
            modes.iter().map(|(_, f)| f(&pcm, cfg)).collect()
        });
        md.push_str("\n## Non-Morse inputs\n\nCharacters per minute of output (non-space), 5 clips per kind; any output is a false decode.\n\n| input | batch | channels all | stream | example (batch or channels) |\n|---|---|---|---|---|\n");
        let mut rows = vec![];
        let mut total = [0.0f64; 3];
        for kind in NOISE_KINDS {
            let mine: Vec<&Vec<String>> = clips.iter().zip(&texts).filter(|((k, _), _)| *k == kind).map(|(_, t)| t).collect();
            let mut cells = vec![];
            for (m, (mname, _)) in modes.iter().enumerate() {
                let cpm = mine.iter().map(|t| chars_per_min(&t[m], secs)).sum::<f64>() / mine.len() as f64;
                total[m] += cpm / NOISE_KINDS.len() as f64;
                cells.push(format!("{cpm:.1}"));
                rows.push(NoiseRow { kind: kind.into(), mode: (*mname).into(), chars_per_min: cpm, example: mine[0][m].chars().take(60).collect() });
            }
            let ex: String = mine[0][1].chars().take(50).collect();
            writeln!(md, "| {kind} | {} | `{}` |", cells.join(" | "), ex.replace('|', "/"))?;
        }
        writeln!(md, "| mean | {:.1} | {:.1} | {:.1} | |", total[0], total[1], total[2])?;
        json.insert("noise".into(), serde_json::to_value(&rows)?);
        println!("noise: chars/min batch {:.1}, channels {:.1}, stream {:.1} (mean over kinds)", total[0], total[1], total[2]);
    }
    std::fs::write(&a.out, md)?;
    std::fs::write(a.out.with_extension("json"), serde_json::to_string_pretty(&json)?)?;
    Ok(())
}
