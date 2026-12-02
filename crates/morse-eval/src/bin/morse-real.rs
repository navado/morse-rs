//! Score the decoder on real recordings against Reverse Beacon Network spots.
//!
//! morse-real --clips data/websdr --rbn data/rbn --out out/real.md
//!
//! Each clip is a WAV plus a JSON with `dial_khz`, `mode` (USB/LSB/CW),
//! `filter_khz` and `start_utc` (see web/websdr/tap.js). `--rbn` is one
//! unzipped RBN daily CSV, or a directory holding `YYYYMMDD/YYYYMMDD.csv`
//! (or `YYYYMMDD.csv`) per day; clips from a day with no RBN data are skipped
//! with a note naming the file to download.
//!
//! Headline: calls confirmed in passband, i.e. our call-shaped tokens that
//! an RBN skimmer spotted inside the clip's passband within ±5 min. The
//! looser "confirmed that day" (spotted anywhere that day) is reported with
//! its chance rate: how often a decoded call with one character changed is
//! still spotted that day. Tokens that would be call-shaped but contain an
//! unreadable character (`*`) are counted separately.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use clap::Parser;
use morse_decoder::{decode_channels, read_wav, ChannelMode, DecoderConfig};
use morse_eval::{call_tokens, chance_match_rate, load_rbn, rbn_file_in, rbn_url, sideband, spots_in, unreadable_call_tokens, ClipWindow, Spot};
use serde::Deserialize;

#[derive(Parser)]
struct Args {
    #[arg(long)]
    clips: PathBuf,
    /// Unzipped RBN daily CSV, or a directory of them (`YYYYMMDD/YYYYMMDD.csv`
    /// or `YYYYMMDD.csv`), looked up by each clip's date.
    #[arg(long)]
    rbn: PathBuf,
    #[arg(long)]
    out: PathBuf,
    /// Minutes of slack around each clip when matching spots.
    #[arg(long, default_value_t = 5)]
    slack_min: i64,
    /// Character prior weight (default: the decoder's).
    #[arg(long)]
    lm_weight: Option<f32>,
    /// Read elements with fixed thresholds instead of the lattice.
    #[arg(long)]
    no_lattice: bool,
    /// Soft detector when the clip fades (1) or never (0); default: the decoder's.
    #[arg(long)]
    soft_auto: Option<u8>,
    /// Soft evidence flips in the lattice (1) or not (0).
    #[arg(long)]
    flips: Option<u8>,
    /// Code packs, comma-separated (`ham` = ham-q,ham-abbr,callsign,contest;
    /// `none` = off); default: the decoder's.
    #[arg(long, value_delimiter = ',')]
    codes: Option<Vec<String>>,
    /// Bonus per complete code token, nats.
    #[arg(long)]
    code_weight: Option<f32>,
    /// Drift tracking (1) or not (0).
    #[arg(long)]
    drift: Option<u8>,
}

#[derive(Deserialize)]
struct Meta {
    id: String,
    start_utc: String,
    dial_khz: f64,
    mode: String,
    filter_khz: [f64; 2],
    seconds: f64,
}

/// RBN spots by UTC date ("YYYY-MM-DD"): one file read up front, or a
/// directory read one day at a time as clips need it.
struct Rbn {
    dir: Option<PathBuf>,
    days: HashMap<String, Option<Vec<Spot>>>,
}

impl Rbn {
    fn open(path: &Path) -> Result<Self> {
        if path.is_dir() {
            return Ok(Rbn { dir: Some(path.to_path_buf()), days: HashMap::new() });
        }
        if !path.is_file() {
            bail!("RBN file {} not found: download a day's spots from {} and unzip them there, or pass a directory", path.display(), rbn_url("YYYYMMDD"));
        }
        let mut days: HashMap<String, Option<Vec<Spot>>> = HashMap::new();
        for s in load_rbn(path)? {
            let d = s.minute_utc.get(..10).unwrap_or_default().to_string();
            days.entry(d).or_insert_with(|| Some(vec![])).get_or_insert_with(Vec::new).push(s);
        }
        Ok(Rbn { dir: None, days })
    }

    /// The day's spots, or None when there is no RBN data for it.
    fn day(&mut self, date: &str) -> Result<Option<&[Spot]>> {
        if !self.days.contains_key(date) {
            let spots = match self.dir.as_deref().and_then(|d| rbn_file_in(d, date)) {
                Some(f) => Some(load_rbn(&f)?),
                None => None,
            };
            self.days.insert(date.to_string(), spots);
        }
        Ok(self.days[date].as_deref())
    }
}

fn main() -> Result<()> {
    let a = Args::parse();
    let mut rbn = Rbn::open(&a.rbn)?;
    let mut missing: Vec<(String, String)> = vec![]; // (clip id, date)
    let mut all_day_calls: HashSet<String> = HashSet::new();
    let mut cfg = DecoderConfig::default();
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
    if let Some(v) = a.soft_auto {
        cfg.soft_auto = v != 0;
    }
    if let Some(v) = a.flips {
        cfg.soft_flips = v != 0;
    }
    if let Some(v) = a.drift {
        cfg.track_drift = v != 0;
    }
    let mut md = String::from("| clip | channels | RBN calls in passband | found | found in merged text | our calls not in RBN | channel texts |\n|---|---|---|---|---|---|---|\n");
    let mut tot_loose = 0usize;
    let (mut tot_exp, mut tot_found, mut tot_false, mut tot_ours, mut minutes) = (0usize, 0usize, 0usize, 0usize, 0.0f64);
    let mut tot_unreadable = 0usize;
    let mut all_ours: Vec<String> = vec![];
    let mut speed_err = vec![];
    let mut metas: Vec<PathBuf> = std::fs::read_dir(&a.clips)?.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().is_some_and(|x| x == "json")).collect();
    metas.sort();
    for mp in metas {
        let m: Meta = serde_json::from_str(&std::fs::read_to_string(&mp)?).with_context(|| format!("reading clip metadata {}", mp.display()))?;
        let wav = mp.with_extension("wav");
        let Ok(pcm) = read_wav(&wav) else { continue };
        if pcm.duration_s() < 5.0 {
            continue;
        }
        let date = m.start_utc.get(..10).unwrap_or_default().to_string();
        let Some(spots) = rbn.day(&date)? else {
            missing.push((m.id.clone(), date));
            continue;
        };
        let day_calls: HashSet<&str> = spots.iter().map(|s| s.dx.as_str()).collect();
        all_day_calls.extend(day_calls.iter().map(|c| c.to_string()));
        minutes += pcm.duration_s() / 60.0;
        // audio tone f -> RF: dial + f on the upper sideband, dial - f on the lower
        let (sign, lo, hi) = sideband(m.dial_khz, &m.mode, m.filter_khz);
        let w = ClipWindow { lo_khz: lo, hi_khz: hi, start_utc: m.start_utc.clone(), seconds: m.seconds, slack_min: a.slack_min };
        let expected = spots_in(spots, &w);
        let chans = decode_channels(&pcm, &cfg, ChannelMode::All);
        let mut ours: Vec<String> = vec![];
        let mut texts = vec![];
        for (c, r) in &chans {
            let rf = m.dial_khz + sign * c.freq_hz as f64 / 1000.0;
            if !r.text.is_empty() {
                texts.push(format!("{rf:.2}: {}", r.text));
            }
            ours.extend(call_tokens(&r.text));
            // speed agreement with the nearest spot in frequency
            if let (Some(wpm), Some(s)) =
                (r.wpm, expected.iter().filter(|s| (s.freq_khz - rf).abs() <= 0.3).min_by(|a, b| (a.freq_khz - rf).abs().total_cmp(&(b.freq_khz - rf).abs())))
            {
                if let (Some(sw), false) = (s.wpm, r.text.is_empty()) {
                    speed_err.push((wpm - sw).abs() as f64);
                }
            }
        }
        let unreadable: HashSet<String> = chans.iter().flat_map(|(_, r)| unreadable_call_tokens(&r.text)).collect();
        tot_unreadable += unreadable.len();
        let ours_set: HashSet<&str> = ours.iter().map(String::as_str).collect();
        all_ours.extend(ours_set.iter().map(|c| c.to_string()));
        let found: Vec<&str> = expected.iter().map(|s| s.dx.as_str()).filter(|c| ours_set.contains(c)).collect();
        // loose: the call appears anywhere in a channel's text with spaces removed (word gaps merged)
        let compact: Vec<String> = chans.iter().map(|(_, r)| r.text.replace(' ', "")).collect();
        let loose: Vec<&str> = expected.iter().map(|s| s.dx.as_str()).filter(|c| compact.iter().any(|t| t.contains(c))).collect();
        tot_loose += loose.len();
        let false_calls: Vec<&str> = ours_set.iter().copied().filter(|c| !day_calls.contains(c)).collect();
        tot_exp += expected.len();
        tot_found += found.len();
        tot_false += false_calls.len();
        tot_ours += ours_set.len();
        writeln!(
            md,
            "| {} | {} | {} | {} | {} | {} | {} |",
            m.id,
            chans.len(),
            expected.iter().map(|s| s.dx.as_str()).collect::<Vec<_>>().join(" "),
            found.join(" "),
            loose.join(" "),
            false_calls.join(" "),
            texts.join("<br>")
        )?;
    }
    let mut missing_days: Vec<&str> = missing.iter().map(|(_, d)| d.as_str()).collect();
    missing_days.sort();
    missing_days.dedup();
    for d in &missing_days {
        let ids: Vec<&str> = missing.iter().filter(|(_, x)| x == d).map(|(i, _)| i.as_str()).collect();
        let place = if rbn.dir.is_some() { "no file for that day in" } else { "not in" };
        eprintln!(
            "morse-real: skipped {} clip(s) from {d}: no RBN spots for that day ({place} {}). RBN publishes a day's spots the next day: {} (unzip to data/rbn/{}/). Clips: {}",
            ids.len(),
            a.rbn.display(),
            rbn_url(d),
            d.replace('-', ""),
            ids.join(" ")
        );
    }
    if minutes == 0.0 {
        bail!("no clip in {} could be scored (each needs a JSON sidecar, at least 5 s of audio and RBN spots for its day)", a.clips.display());
    }
    let day_calls: HashSet<&str> = all_day_calls.iter().map(String::as_str).collect();
    speed_err.sort_by(|a, b| a.total_cmp(b));
    let confirmed_day = tot_ours - tot_false;
    all_ours.sort();
    let chance = chance_match_rate(&all_ours, &day_calls, 20, 5);
    let mut config = if cfg.lattice { format!("lattice, lm_weight {}", cfg.lm_weight) } else { "thresholds".into() };
    config.push_str(&format!(", soft_auto {}, soft flips {}, drift tracking {}", cfg.soft_auto, cfg.soft_flips, cfg.track_drift));
    let summary = format!(
        "Decoder: {config}; {minutes:.1} min of audio, {n_exp} RBN calls spotted in the clips' passbands (±{slack} min).\n\n\
| metric | value |\n|---|---|\n\
| **confirmed in passband ±{slack} min** | **{tot_found}** ({:.1} % of {n_exp}) |\n\
| found anywhere in the text (spaces removed) | {tot_loose} |\n\
| call-shaped tokens | {tot_ours} |\n\
| confirmed that day (any frequency) | {confirmed_day} ({:.1} %) |\n\
| unconfirmed | {tot_false} ({:.2} per min) |\n\
| chance rate of 'confirmed that day' (one character changed) | {:.1} % |\n\
| tokens with unreadable chars (`*`, call-shaped otherwise) | {tot_unreadable} |\n\
| speed abs(ours − RBN), median | {} WPM over {} channels |\n\n",
        100.0 * tot_found as f64 / tot_exp.max(1) as f64,
        100.0 * confirmed_day as f64 / tot_ours.max(1) as f64,
        tot_false as f64 / minutes.max(1e-9),
        100.0 * chance,
        speed_err.get(speed_err.len() / 2).map_or("-".into(), |x| format!("{x:.1}")),
        speed_err.len(),
        n_exp = tot_exp,
        slack = a.slack_min,
    );
    let skipped = if missing.is_empty() { String::new() } else { format!("Skipped {} clip(s) with no RBN spots for their day ({}).\n\n", missing.len(), missing_days.join(", ")) };
    std::fs::write(&a.out, format!("# Real recordings vs RBN\n\n{summary}{skipped}{md}"))?;
    std::fs::write(
        a.out.with_extension("json"),
        serde_json::to_string_pretty(&serde_json::json!({
            "config": config, "minutes": minutes, "rbn_in_passband": tot_exp, "confirmed_in_passband": tot_found,
            "found_anywhere": tot_loose, "call_tokens": tot_ours, "confirmed_day": confirmed_day, "unconfirmed": tot_false,
            "chance_rate": chance, "unreadable_tokens": tot_unreadable,
        }))?,
    )?;
    print!("{summary}");
    Ok(())
}
