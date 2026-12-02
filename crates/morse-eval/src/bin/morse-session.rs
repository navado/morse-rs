//! M10: does session state help? Cold start vs resuming a snapshot of the
//! same station (taken from an earlier, different message), manual priors,
//! and wrong priors (speed 2x / 0.5x, carrier 300 Hz off), on generated ham
//! traffic at 12 / 6 / 3 / 0 dB.
//!
//! morse-session --out out/m10-session.md [--cases 16]
//!
//! Per case: time to first correct character (from the first key-down),
//! CER of the text shown at 10 s (live, before flush) and after flush, and
//! for wrong priors the time until the decoder's carrier and speed are right
//! and stay right (recovery).

use std::fmt::Write as _;
use std::path::PathBuf;

use anyhow::Result;
use clap::Parser;
use morse_core::{encode, timeline, EncodeOpts, TimingParams};
use morse_decoder::{Pcm, Priors, SessionState, StreamConfig, StreamDecoder, StreamEvent};
use morse_eval::{cer, ham_corpus, normalize};
use morse_synth::{render_audio, ChannelParams, QrmTone, ToneParams};
use rand::rngs::StdRng;
use rand::{RngExt, SeedableRng};

const SR: u32 = 8000;
const LEAD_S: f64 = 0.5;
const WINDOW_S: f64 = 10.0;
const SEED: u64 = 20_261_201;
const SNRS: [f32; 4] = [12.0, 6.0, 3.0, 0.0];
const CHUNK_S: f64 = 0.02;

#[derive(Parser)]
struct Args {
    #[arg(long)]
    out: PathBuf,
    /// Cases per SNR.
    #[arg(long, default_value_t = 16)]
    cases: usize,
}

struct Station {
    wpm: f32,
    freq: f32,
    jitter: f32,
}

/// Words of ham traffic that key within `max_s` at `st`'s speed. A first
/// word that alone is too long is skipped, so the text is never empty.
fn message(words: &[&str], start: usize, st: &Station, max_s: f64) -> String {
    let mut text = String::new();
    for w in words.iter().cycle().skip(start) {
        let cand = if text.is_empty() { w.to_string() } else { format!("{text} {w}") };
        let t = TimingParams { wpm: st.wpm, jitter: 0.0, ..Default::default() };
        let spans = timeline(&encode(&cand, EncodeOpts::default()).unwrap(), &t).unwrap();
        if spans.last().map_or(0.0, |s| s.start_s + s.dur_s) > max_s {
            if text.is_empty() {
                continue;
            }
            break;
        }
        text = cand;
    }
    text
}

fn render(text: &str, st: &Station, snr: f32, seed: u64, total_s: f64, qrm: Vec<QrmTone>) -> Pcm {
    let t = TimingParams { wpm: st.wpm, jitter: st.jitter, seed, ..Default::default() };
    let spans = timeline(&encode(text, EncodeOpts::default()).unwrap(), &t).unwrap();
    let tone = ToneParams { freq_hz: st.freq, ..Default::default() };
    // noise continues after the message: render with a long tail
    let ch = ChannelParams { snr_db: Some(snr), seed: seed ^ 0x5bd1_e995, qrm, ..Default::default() };
    let mut x = render_audio(&spans, &tone, &ch, SR, LEAD_S as f32).unwrap();
    let n = (total_s * SR as f64) as usize;
    if x.len() < n {
        // extend with noise of the same level from a silent render
        let quiet = render_audio(&[morse_core::KeySpan { on: false, start_s: 0.0, dur_s: total_s }], &tone, &ch, SR, 0.0).unwrap();
        x.extend_from_slice(&quiet[x.len().min(quiet.len())..n.min(quiet.len())]);
    }
    x.truncate(n);
    Pcm { sr: SR, samples: x }
}

#[derive(Default, Clone)]
struct Run {
    /// Time to first correct character from the first key-down, s (None: never).
    ttfc: Option<f64>,
    cer_live: f64,
    cer_final: f64,
    /// Carrier and speed right from here on (None: not by the end).
    settled: Option<f64>,
}

fn run(dec: &mut StreamDecoder, pcm: &Pcm, reference: &str, st: &Station) -> Run {
    let first = normalize(reference).chars().next().unwrap_or(' ');
    let chunk = (CHUNK_S * SR as f64) as usize;
    let mut r = Run::default();
    let mut good_since: Option<f64> = None;
    let mut n = 0usize;
    let mut live = String::new();
    let mut seen_meta = false;
    let track = |evs: &[StreamEvent], t: f64, good_since: &mut Option<f64>, seen: &mut bool| {
        for e in evs {
            if let StreamEvent::Meta { carrier_hz, wpm, .. } = e {
                let ok = carrier_hz.is_some_and(|c| (c - st.freq).abs() <= 20.0) && wpm.is_some_and(|w| (w / st.wpm - 1.0).abs() <= 0.15);
                *seen = true;
                if ok {
                    good_since.get_or_insert(t);
                } else if wpm.is_some() {
                    *good_since = None;
                }
            }
        }
    };
    for c in pcm.samples.chunks(chunk) {
        dec.push(c);
        n += c.len();
        let t = n as f64 / SR as f64;
        let evs = dec.poll();
        track(&evs, t, &mut good_since, &mut seen_meta);
        if r.ttfc.is_none() && normalize(&dec.text()).starts_with(first) {
            r.ttfc = Some(t - LEAD_S);
        }
        if t >= WINDOW_S && live.is_empty() {
            live = dec.text();
        }
    }
    r.cer_live = cer(reference, &live);
    let evs = dec.flush();
    track(&evs, WINDOW_S, &mut good_since, &mut seen_meta);
    r.cer_final = cer(reference, dec.final_text());
    r.settled = good_since.map(|t| t - LEAD_S);
    r
}

fn mean(xs: &[f64]) -> f64 {
    xs.iter().sum::<f64>() / xs.len().max(1) as f64
}

fn median(mut xs: Vec<f64>) -> f64 {
    xs.sort_by(|a, b| a.total_cmp(b));
    if xs.is_empty() {
        return f64::NAN;
    }
    xs[xs.len() / 2]
}

const MODES: [&str; 10] = [
    "cold",
    "resume fresh",
    "resume 15 min",
    "manual wpm+carrier",
    "wrong wpm x2",
    "wrong wpm x0.5",
    "wrong carrier +300 Hz",
    "wrong both, 2 h old",
    "QRM: cold",
    "QRM: resume fresh",
];

fn main() -> Result<()> {
    let a = Args::parse();
    let corpus = ham_corpus(200_000, SEED);
    let words: Vec<&str> = corpus.split_whitespace().collect();
    let mut rng = StdRng::seed_from_u64(SEED);
    let cfg = StreamConfig::default();
    // runs[snr][mode]
    let mut runs: Vec<Vec<Vec<Run>>> = vec![vec![vec![]; MODES.len()]; SNRS.len()];
    // batch[snr][clean, qrm] -> [cold, snapshot priors, manual priors] CER
    let mut batch: Vec<[Vec<[f64; 3]>; 2]> = vec![[vec![], vec![]]; SNRS.len()];
    for (si, &snr) in SNRS.iter().enumerate() {
        for _ in 0..a.cases {
            let st = Station { wpm: rng.random_range(16.0..30.0f32).round(), freq: rng.random_range(550.0..900.0f32).round(), jitter: 0.1 };
            // an earlier session with the same station: another message, 20 s
            let before = message(&words, rng.random_range(0..words.len()), &st, 18.0);
            let pcm0 = render(&before, &st, snr, rng.random(), 20.0, vec![]);
            let mut d0 = StreamDecoder::new(SR, cfg);
            d0.push(&pcm0.samples);
            d0.flush();
            let snap = d0.snapshot();
            let snap = SessionState::from_json(&snap.to_json()).expect("round trip");
            // this session: a 10 s window
            let text = message(&words, rng.random_range(0..words.len()), &st, WINDOW_S - LEAD_S - 1.5);
            let seed: u64 = rng.random();
            let pcm = render(&text, &st, snr, seed, WINDOW_S, vec![]);
            // the same with a 3 dB stronger station 250 Hz away
            let other = message(&words, rng.random_range(0..words.len()), &Station { wpm: 25.0, ..st }, WINDOW_S);
            let qrm = vec![QrmTone { freq_hz: st.freq + 250.0, rel_db: 3.0, wpm: 25.0, text: other }];
            let pcm_qrm = render(&text, &st, snr, seed, WINDOW_S, qrm);
            let manual = Priors { wpm: Some(st.wpm), carrier_hz: Some(st.freq), ..Default::default() };
            for (k, p) in [&pcm, &pcm_qrm].into_iter().enumerate() {
                let c = morse_decoder::decode_pcm(p, &cfg.decoder);
                let w = morse_decoder::decode_pcm_with_priors(p, &cfg.decoder, &Priors::from_session(&snap, 0.0, morse_decoder::DEFAULT_HALF_LIFE_S));
                let m = morse_decoder::decode_pcm_with_priors(p, &cfg.decoder, &manual);
                batch[si][k].push([cer(&text, &c.text), cer(&text, &w.text), cer(&text, &m.text)]);
            }
            let hl = morse_decoder::DEFAULT_HALF_LIFE_S;
            let t_snap = snap.header.created_unix_ms.unwrap_or(0);
            let wrong = |wpm: f32, freq: f32| Priors { wpm: Some(wpm), carrier_hz: Some(freq), ..Default::default() };
            for (mi, mode) in MODES.iter().enumerate() {
                let mut d = match *mode {
                    "cold" => StreamDecoder::new(SR, cfg),
                    "resume fresh" => StreamDecoder::resume_with(SR, cfg, &snap, hl, Some(t_snap)),
                    "resume 15 min" => StreamDecoder::resume_with(SR, cfg, &snap, hl, Some(t_snap + 900_000)),
                    "manual wpm+carrier" => StreamDecoder::with_priors(SR, cfg, &wrong(st.wpm, st.freq)),
                    "wrong wpm x2" => StreamDecoder::with_priors(SR, cfg, &wrong(2.0 * st.wpm, st.freq)),
                    "wrong wpm x0.5" => StreamDecoder::with_priors(SR, cfg, &wrong(0.5 * st.wpm, st.freq)),
                    "wrong carrier +300 Hz" => StreamDecoder::with_priors(SR, cfg, &wrong(st.wpm, st.freq + 300.0)),
                    "QRM: cold" => StreamDecoder::new(SR, cfg),
                    "QRM: resume fresh" => StreamDecoder::resume_with(SR, cfg, &snap, hl, Some(t_snap)),
                    _ => {
                        let mut s = snap.clone();
                        for c in &mut s.channels {
                            c.carrier_hz = Some(st.freq + 300.0);
                            if let Some(t) = c.timing.as_mut() {
                                t.wpm *= 2.0;
                            }
                        }
                        StreamDecoder::resume_with(SR, cfg, &s, hl, Some(t_snap + 7_200_000))
                    }
                };
                let input = if mode.starts_with("QRM") { &pcm_qrm } else { &pcm };
                runs[si][mi].push(run(&mut d, input, &text, &st));
            }
        }
    }
    let mut md = String::new();
    writeln!(md, "# M10 session state: cold start vs resume\n")?;
    writeln!(md, "{} cases per SNR; ham traffic, 16-30 WPM, 550-900 Hz, jitter 0.1, 8 kHz, 20 ms chunks. Window 10 s (message keyed within 8 s). Snapshot from an earlier 20 s message of the same station at the same SNR.\n", a.cases)?;
    writeln!(md, "TTFC: time from the first key-down until the shown text starts with the right character (median; mean in brackets; misses count as 10 s). CER live: text shown at 10 s; CER final: after flush. Settled: carrier within 20 Hz and speed within 15 % from then on (median over cases that settle; count that never do).\n")?;
    writeln!(md, "| SNR | mode | TTFC median (mean) s | CER live % | CER final % | settled median s | never settled |")?;
    writeln!(md, "|---|---|---|---|---|---|---|")?;
    let mut json = vec![];
    for (si, &snr) in SNRS.iter().enumerate() {
        for (mi, mode) in MODES.iter().enumerate() {
            let rs = &runs[si][mi];
            let tt: Vec<f64> = rs.iter().map(|r| r.ttfc.unwrap_or(WINDOW_S)).collect();
            let live = 100.0 * mean(&rs.iter().map(|r| r.cer_live).collect::<Vec<_>>());
            let fin = 100.0 * mean(&rs.iter().map(|r| r.cer_final).collect::<Vec<_>>());
            let st: Vec<f64> = rs.iter().filter_map(|r| r.settled).collect();
            let never = rs.len() - st.len();
            writeln!(md, "| {snr} dB | {mode} | {:.2} ({:.2}) | {live:.1} | {fin:.1} | {:.2} | {never} |", median(tt.clone()), mean(&tt), median(st.clone()))?;
            json.push(serde_json::json!({"snr_db": snr, "mode": mode, "ttfc_median_s": median(tt.clone()), "ttfc_mean_s": mean(&tt), "cer_live": live, "cer_final": fin, "settled_median_s": median(st), "never_settled": never}));
        }
    }
    writeln!(md, "\nBatch (`decode_pcm` vs `decode_pcm_with_priors`), CER % of the 10 s window; QRM: a 3 dB stronger station 250 Hz above.\n")?;
    writeln!(md, "| SNR | input | cold | snapshot priors | manual wpm+carrier |")?;
    writeln!(md, "|---|---|---|---|---|")?;
    for (si, &snr) in SNRS.iter().enumerate() {
        for (k, name) in ["clean channel", "QRM"].iter().enumerate() {
            let b = &batch[si][k];
            let m = |j: usize| 100.0 * mean(&b.iter().map(|x| x[j]).collect::<Vec<_>>());
            writeln!(md, "| {snr} dB | {name} | {:.1} | {:.1} | {:.1} |", m(0), m(1), m(2))?;
            json.push(serde_json::json!({"snr_db": snr, "batch": name, "cer_cold": m(0), "cer_snapshot": m(1), "cer_manual": m(2)}));
        }
    }
    std::fs::write(&a.out, &md)?;
    std::fs::write(a.out.with_extension("json"), serde_json::to_string_pretty(&json)?)?;
    print!("{md}");
    Ok(())
}
