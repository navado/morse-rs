//! Score the decoder on real recordings against Reverse Beacon Network spots.
//!
//! morse-real --clips data/websdr --rbn 20261129.csv --out out/real.md
//!
//! Each clip is a WAV plus a JSON with `dial_khz`, `mode` (USB/LSB/CW),
//! `filter_khz` and `start_utc` (see tools/websdr/tap.js).
//!
//! Headline: calls confirmed in passband, i.e. our call-shaped tokens that
//! an RBN skimmer spotted inside the clip's passband within ±5 min. The
//! looser "confirmed that day" (spotted anywhere that day) is reported with
//! its chance rate: how often a decoded call with one character changed is
//! still spotted that day. Tokens that would be call-shaped but contain an
//! unreadable character (`*`) are counted separately.

use std::collections::HashSet;
use std::fmt::Write as _;
use std::path::PathBuf;

use anyhow::Result;
use clap::Parser;
use morse_decoder::{decode_channels, read_wav, ChannelMode, DecoderConfig};
use morse_eval::{call_tokens, chance_match_rate, load_rbn, spots_in, unreadable_call_tokens, ClipWindow};
use serde::Deserialize;

#[derive(Parser)]
struct Args {
    #[arg(long)]
    clips: PathBuf,
    /// Unzipped RBN daily CSV.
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

fn main() -> Result<()> {
    let a = Args::parse();
    let spots = load_rbn(&a.rbn)?;
    let day_calls: HashSet<&str> = spots.iter().map(|s| s.dx.as_str()).collect();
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
        let m: Meta = serde_json::from_str(&std::fs::read_to_string(&mp)?)?;
        let wav = mp.with_extension("wav");
        let Ok(pcm) = read_wav(&wav) else { continue };
        if pcm.duration_s() < 5.0 {
            continue;
        }
        minutes += pcm.duration_s() / 60.0;
        // audio tone f -> RF: USB dial + f, LSB dial - f; CW as USB around the dial
        let sign = if m.mode.eq_ignore_ascii_case("LSB") { -1.0 } else { 1.0 };
        let (lo, hi) = (m.dial_khz + sign * m.filter_khz[0], m.dial_khz + sign * m.filter_khz[1]);
        let w = ClipWindow { lo_khz: lo.min(hi), hi_khz: lo.max(hi), start_utc: m.start_utc.clone(), seconds: m.seconds, slack_min: a.slack_min };
        let expected = spots_in(&spots, &w);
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
    std::fs::write(&a.out, format!("# Real recordings vs RBN\n\n{summary}{md}"))?;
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
