//! Held-out synthetic evaluation and the non-Morse (noise) set.
//!
//! morse-heldout --out out/heldout.md [--seeds 1000..1004] [--texts v1|fresh] [--set synth|noise|realistic|all] [--stream] [--config JSON]
//!
//! Tune on seeds 1000-1999 with the v1 texts (the default); report once on
//! seeds 9001..9010 with `--texts fresh`. Per group the report gives the
//! mean CER over the seeds and its range (lowest and highest seed). The old
//! report seed 20261130 was used while tuning and is not a held-out check.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::PathBuf;

use anyhow::Result;
use clap::Parser;
use morse_decoder::{decode_channels, decode_pcm, ChannelMode, DecoderConfig, StreamConfig, StreamDecoder};
use morse_eval::{cer, chars_per_min, heldout_cases_with, noise_pcm, realistic_cases, wer, HeldoutCase, TextSet, NOISE_KINDS, REALISTIC_CONDS};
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
    /// Which set: synth, noise, realistic or all.
    #[arg(long, default_value = "all")]
    set: String,
    /// Seeds: `a..b` (inclusive), `a,b,c` or one seed. Tuning: 1000-1999;
    /// reporting: 9001..9010 with `--texts fresh`.
    #[arg(long, default_value = "1000..1004")]
    seeds: String,
    /// Text set: v1 (seen in tuning) or fresh (report only).
    #[arg(long, default_value = "v1")]
    texts: TextSet,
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
    /// One seed (same as `--seeds N`).
    #[arg(long)]
    seed: Option<u64>,
    /// Seconds per noise clip (one clip per kind and seed).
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

/// A group over several seeds: mean of the per-seed means, and their range.
#[derive(Serialize, Default, Clone)]
struct Agg {
    /// Cases per seed.
    n: usize,
    cer: f64,
    cer_min: f64,
    cer_max: f64,
    wer: f64,
    per_seed: Vec<f64>,
}

fn parse_seeds(s: &str) -> Result<Vec<u64>> {
    let mut out = vec![];
    for part in s.split(',').filter(|p| !p.trim().is_empty()) {
        match part.split_once("..") {
            Some((a, b)) => {
                let (a, b): (u64, u64) = (a.trim().parse()?, b.trim().trim_start_matches('=').parse()?);
                anyhow::ensure!(a <= b && b - a < 10_000, "bad seed range {part}");
                out.extend(a..=b);
            }
            None => out.push(part.trim().parse()?),
        }
    }
    anyhow::ensure!(!out.is_empty(), "no seeds");
    Ok(out)
}

/// Per-seed cells of `cases` (keyed by `group(case)` names), aggregated.
fn aggregate(cases: &[HeldoutCase], res: &[(f64, f64)], seeds: &[u64], per_seed: usize, groups: &dyn Fn(&HeldoutCase) -> Vec<String>) -> BTreeMap<String, Agg> {
    let mut per: Vec<BTreeMap<String, Cell>> = vec![BTreeMap::new(); seeds.len()];
    for (i, (c, r)) in cases.iter().zip(res).enumerate() {
        let s = i / per_seed;
        for k in groups(c) {
            let e = per[s].entry(k).or_default();
            e.n += 1;
            e.cer += r.0;
            e.wer += r.1;
        }
    }
    let mut out: BTreeMap<String, Agg> = BTreeMap::new();
    for m in &per {
        for (k, e) in m {
            let a = out.entry(k.clone()).or_insert_with(|| Agg { cer_min: f64::INFINITY, cer_max: f64::NEG_INFINITY, ..Default::default() });
            let (c, w) = (e.cer / e.n as f64, e.wer / e.n as f64);
            a.n = e.n;
            a.per_seed.push(c);
            a.cer += c / per.len() as f64;
            a.wer += w / per.len() as f64;
            a.cer_min = a.cer_min.min(c);
            a.cer_max = a.cer_max.max(c);
        }
    }
    out
}

fn agg_row(k: &str, a: &Agg) -> String {
    format!("| {k} | {} | {:.2} | {:.2}–{:.2} | {:.2} |", a.n, 100.0 * a.cer, 100.0 * a.cer_min, 100.0 * a.cer_max, 100.0 * a.wer)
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
    let seeds = match a.seed {
        Some(s) => vec![s],
        None => parse_seeds(&a.seeds)?,
    };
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
    let seed_desc = if seeds.len() == 1 { format!("seed {}", seeds[0]) } else { format!("{} seeds {}..{}", seeds.len(), seeds[0], seeds[seeds.len() - 1]) };
    let mut md =
        format!("# Held-out evaluation: {name}\n\n{seed_desc}, text set `{}`. CER is the mean over the seeds; the range is the lowest and highest seed.\n\n", a.texts.name());
    let mut json = serde_json::Map::new();
    json.insert("seeds".into(), serde_json::to_value(&seeds)?);
    json.insert("texts".into(), a.texts.name().into());

    let decode = |c: &HeldoutCase| {
        let pcm = c.render();
        let got = if a.stream { stream_text(&pcm, cfg) } else { decode_pcm(&pcm, &cfg).text };
        (cer(&c.text, &got), wer(&c.text, &got))
    };

    if a.set == "synth" || a.set == "all" {
        let per_seed = heldout_cases_with(seeds[0], a.texts).len();
        let cases: Vec<HeldoutCase> = seeds.iter().flat_map(|&s| heldout_cases_with(s, a.texts)).collect();
        let res: Vec<(f64, f64)> = par_map(&cases, decode);
        let groups = |c: &HeldoutCase| {
            let band = match c.snr_db {
                Some(s) if s < 3.0 => "0dB",
                _ => ">=3dB",
            };
            let mut g = vec![format!("cell {} snr={} jitter={}", c.kind, c.snr_tag(), c.jitter), format!("band {band} {}", c.kind), format!("band {band} all"), "all".into()];
            if band == ">=3dB" {
                g.push(format!("jitter {} >=3dB", c.jitter));
            }
            g
        };
        let cells = aggregate(&cases, &res, &seeds, per_seed, &groups);
        let all = &cells["all"];
        writeln!(
            md,
            "## Main grid\n\n{per_seed} cases per seed (texts, seeds and repeats separate from M1); mean CER {:.2} % (range {:.2}–{:.2}), mean WER {:.2} %.\n",
            100.0 * all.cer,
            100.0 * all.cer_min,
            100.0 * all.cer_max,
            100.0 * all.wer
        )?;
        md.push_str("| group | n per seed | CER % | range | WER % |\n|---|---|---|---|---|\n");
        for (k, e) in cells.iter().filter(|(k, _)| !k.starts_with("cell") && *k != "all") {
            writeln!(md, "{}", agg_row(k, e))?;
        }
        md.push_str("\n| kind | SNR dB | jitter | n per seed | CER % | range | WER % |\n|---|---|---|---|---|---|---|\n");
        for (k, e) in cells.iter().filter(|(k, _)| k.starts_with("cell")) {
            let p: Vec<&str> = k.split(' ').collect();
            writeln!(
                md,
                "| {} | {} | {} | {} | {:.2} | {:.2}–{:.2} | {:.2} |",
                p[1],
                &p[2][4..],
                &p[3][7..],
                e.n,
                100.0 * e.cer,
                100.0 * e.cer_min,
                100.0 * e.cer_max,
                100.0 * e.wer
            )?;
        }
        json.insert("overall_cer".into(), all.cer.into());
        json.insert("cells".into(), serde_json::to_value(&cells)?);
        let g = |k: &str| cells.get(k).map_or(f64::NAN, |a| 100.0 * a.cer);
        println!(
            "held-out: {} cases, mean CER {:.2} %; >=3dB {:.2} %, 0dB {:.2} %, jitter 0.25 {:.2} %, rand >=3dB {:.2} %",
            res.len(),
            100.0 * all.cer,
            g("band >=3dB all"),
            g("band 0dB all"),
            g("jitter 0.25 >=3dB"),
            g("band >=3dB rand")
        );
    }

    if a.set == "realistic" || a.set == "all" {
        let per_seed = realistic_cases(seeds[0], a.texts).len();
        let cases: Vec<HeldoutCase> = seeds.iter().flat_map(|&s| realistic_cases(s, a.texts)).collect();
        let res: Vec<(f64, f64)> = par_map(&cases, decode);
        let cells = aggregate(&cases, &res, &seeds, per_seed, &|c| vec![format!("cond {}", c.cond), format!("cond {} {}", c.cond, c.kind), "all".into()]);
        writeln!(md, "\n## Realistic channels and fists\n\n{per_seed} cases per seed: Watterson-like flat Rayleigh fading at 12 dB (Doppler spread 0.1, 0.5, 2 Hz), Rician (K 6 dB, 1 Hz) at 6 dB, receiver CW filter 250 / 500 Hz at 6 dB, AGC pumping (500 Hz filter) at 12 dB, and at 12 dB a bug key, heavy weighting (+0.35 dit), light sending (dah 2.3 dits, -0.1 dit) and speed drift (10 %, 8 s); 5 % hand jitter except the bug. {} to {} WPM, English, ham and random groups.\n", morse_eval::REALISTIC_WPMS[0], morse_eval::REALISTIC_WPMS[3])?;
        md.push_str("| condition | n per seed | CER % | range | WER % |\n|---|---|---|---|---|\n");
        for cond in REALISTIC_CONDS {
            writeln!(md, "{}", agg_row(cond, &cells[&format!("cond {cond}")]))?;
        }
        writeln!(md, "{}", agg_row("all", &cells["all"]))?;
        json.insert("realistic".into(), serde_json::to_value(&cells)?);
        let summary: Vec<String> = REALISTIC_CONDS.iter().map(|c| format!("{c} {:.1}", 100.0 * cells[&format!("cond {c}")].cer)).collect();
        println!("realistic: mean CER {:.2} % ({})", 100.0 * cells["all"].cer, summary.join(", "));
    }

    if a.set == "noise" || a.set == "all" {
        let secs = a.noise_secs;
        let clips: Vec<(&str, u64)> = NOISE_KINDS.iter().flat_map(|k| seeds.iter().map(move |&s| (*k, s))).collect();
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
        writeln!(md, "\n## Non-Morse inputs\n\nCharacters per minute of output (non-space), one {secs:.0} s clip per kind and seed ({} per kind); any output is a false decode.\n\n| input | batch | channels all | stream | example (batch or channels) |\n|---|---|---|---|---|", seeds.len())?;
        let mut rows = vec![];
        let mut total = [0.0f64; 3];
        for kind in NOISE_KINDS {
            let mine: Vec<&Vec<String>> = clips.iter().zip(&texts).filter(|((k, _), _)| *k == kind).map(|(_, t)| t).collect();
            let mut cells = vec![];
            for (m, (mname, _)) in modes.iter().enumerate() {
                let cpm = mine.iter().map(|t| chars_per_min(&t[m], secs)).sum::<f64>() / mine.len() as f64;
                total[m] += cpm / NOISE_KINDS.len() as f64;
                cells.push(format!("{cpm:.1}"));
                let ex = mine.iter().map(|t| &t[m]).find(|t| !t.is_empty()).map_or(String::new(), |t| t.chars().take(60).collect());
                rows.push(NoiseRow { kind: kind.into(), mode: (*mname).into(), chars_per_min: cpm, example: ex });
            }
            let ex: String = mine.iter().flat_map(|t| [&t[0], &t[1]]).find(|t| !t.is_empty()).map_or(String::new(), |t| t.chars().take(50).collect());
            writeln!(md, "| {kind} | {} | `{}` |", cells.join(" | "), ex.replace('|', "/"))?;
        }
        writeln!(md, "| mean | {:.1} | {:.1} | {:.1} | |", total[0], total[1], total[2])?;
        json.insert("noise".into(), serde_json::to_value(&rows)?);
        let per_kind: Vec<String> = NOISE_KINDS
            .iter()
            .map(|k| {
                format!(
                    "{k} {:.1}/{:.1}",
                    rows.iter().find(|r| r.kind == *k && r.mode == "batch").map_or(0.0, |r| r.chars_per_min),
                    rows.iter().find(|r| r.kind == *k && r.mode == "stream").map_or(0.0, |r| r.chars_per_min)
                )
            })
            .collect();
        println!("noise: chars/min batch {:.1}, channels {:.1}, stream {:.1} (mean over kinds; batch/stream: {})", total[0], total[1], total[2], per_kind.join(", "));
    }
    std::fs::write(&a.out, md)?;
    std::fs::write(a.out.with_extension("json"), serde_json::to_string_pretty(&json)?)?;
    Ok(())
}
