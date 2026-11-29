//! Survey real recordings: list the strongest steady carriers in each WAV
//! and decode each one separately (a preview of M4's multi-channel mode).
//!
//! cargo run --release -p morse-decoder --example survey -- data/websdr/*.wav

use morse_decoder::{analyse, baseband, envelope_bb, read_wav, tokens, Analysis, Baseband, DecoderConfig};
use rustfft::{num_complex::Complex, FftPlanner};

fn peaks(samples: &[f32], sr: u32, max: usize) -> Vec<(f32, f32)> {
    let n = 1024usize;
    let fft = FftPlanner::<f64>::new().plan_fft_forward(n);
    let win: Vec<f64> = (0..n).map(|i| 0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / n as f64).cos()).collect();
    let mut acc = vec![0.0f64; n / 2];
    let mut buf = vec![Complex::new(0.0, 0.0); n];
    let mut s = 0;
    while s + n <= samples.len() {
        for i in 0..n {
            buf[i] = Complex::new(samples[s + i] as f64 * win[i], 0.0);
        }
        fft.process(&mut buf);
        for (a, b) in acc.iter_mut().zip(&buf) {
            *a += b.norm_sqr();
        }
        s += n / 2;
    }
    let bin = sr as f64 / n as f64;
    let (lo, hi) = ((250.0 / bin) as usize, ((0.45 * sr as f64) / bin) as usize);
    let mut sorted = acc[lo..hi].to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let floor = sorted[sorted.len() / 2].max(1e-30);
    let mut out: Vec<(f32, f32)> = vec![];
    let mut cand: Vec<usize> = (lo + 1..hi - 1).filter(|&k| acc[k] > acc[k - 1] && acc[k] >= acc[k + 1]).collect();
    cand.sort_by(|&a, &b| acc[b].total_cmp(&acc[a]));
    for k in cand {
        let f = (k as f64 * bin) as f32;
        let db = (10.0 * (acc[k] / floor).log10()) as f32;
        if db < 6.0 || out.len() >= max {
            break;
        }
        if out.iter().all(|&(g, _)| (g - f).abs() > 40.0) {
            out.push((f, db));
        }
    }
    out
}

/// Timing jitter: spread of log(duration / nearest grid length) over interior events.
fn jitter(a: &Analysis) -> f64 {
    let u = a.est.dit_s;
    let first = a.events.iter().position(|e| e.on).unwrap_or(0);
    let last = a.events.iter().rposition(|e| e.on).unwrap_or(0);
    let r: Vec<f64> = a.events[first..=last.max(first)]
        .iter()
        .map(|e| {
            let ks: &[f64] = if e.on { &[1.0, 3.0] } else { &[1.0, 3.0, 7.0] };
            ks.iter().map(|k| (e.dur_s / (k * u)).ln()).min_by(|x, y| x.abs().total_cmp(&y.abs())).unwrap_or(0.0)
        })
        .filter(|r| r.abs() < 0.5)
        .collect();
    if r.len() < 3 {
        return f64::NAN;
    }
    let m = r.iter().sum::<f64>() / r.len() as f64;
    (r.iter().map(|x| (x - m).powi(2)).sum::<f64>() / r.len() as f64).sqrt()
}

/// Fading depth: p90/p10 of per-mark levels, dB.
fn qsb_db(bb: &Baseband, a: &Analysis) -> f64 {
    let env = envelope_bb(bb, (0.5 * a.est.dit_s) as f32);
    let rate = env.rate_hz as f64;
    let mut lv: Vec<f64> = a
        .events
        .iter()
        .filter(|e| e.on)
        .filter_map(|e| {
            let (i0, i1) = (((e.start_s - bb.start_s) * rate) as usize, ((e.start_s - bb.start_s + e.dur_s) * rate) as usize);
            let s = env.values.get(i0..i1.min(env.values.len()))?;
            (!s.is_empty()).then(|| s.iter().map(|&v| v as f64).sum::<f64>() / s.len() as f64)
        })
        .collect();
    if lv.len() < 5 {
        return f64::NAN;
    }
    lv.sort_by(|a, b| a.total_cmp(b));
    let q = |p: f64| lv[((lv.len() - 1) as f64 * p) as usize].max(1e-9);
    20.0 * (q(0.9) / q(0.1)).log10()
}

fn med(mut v: Vec<f64>) -> String {
    v.retain(|x| x.is_finite());
    if v.is_empty() {
        return "-".into();
    }
    v.sort_by(|a, b| a.total_cmp(b));
    format!("p10 {:.2}  p50 {:.2}  p90 {:.2}  (n={})", v[v.len() / 10], v[v.len() / 2], v[v.len() * 9 / 10], v.len())
}

fn main() -> anyhow::Result<()> {
    let (mut wpms, mut jits, mut qsbs, mut snrs, mut gaps) = (vec![], vec![], vec![], vec![], vec![]);
    let cfg = DecoderConfig::default();
    for path in std::env::args().skip(1) {
        let pcm = read_wav(std::path::Path::new(&path))?;
        println!("== {} ({:.0} s)", path.rsplit('/').next().unwrap_or(&path), pcm.duration_s());
        let pk = peaks(&pcm.samples, pcm.sr, 6);
        for &(f, _) in &pk {
            if let Some(g) = pk.iter().map(|&(h, _)| (h - f).abs()).filter(|&d| d > 0.0).min_by(|a, b| a.total_cmp(b)) {
                gaps.push(g as f64);
            }
        }
        for (f, db) in pk {
            let bb = baseband(&pcm, f);
            match analyse(&bb, &cfg, None, false) {
                Some(a) => {
                    let text: String = tokens(&a.events, &a.est, true).iter().map(|t| t.text.as_str()).collect();
                    let ok = if a.misfit <= cfg.max_misfit { "ok " } else { "low" };
                    let (j, q) = (jitter(&a), qsb_db(&bb, &a));
                    println!("  {f:7.1} Hz {db:5.1} dB  {:4.1} WPM  misfit {:.3} {ok} jit {:4.1}% qsb {:4.1} dB  {}", a.est.wpm, a.misfit, j * 100.0, q, text);
                    snrs.push(db as f64);
                    if a.misfit <= cfg.max_misfit {
                        wpms.push(a.est.wpm as f64);
                        jits.push(j * 100.0);
                        qsbs.push(q);
                    }
                }
                None => println!("  {f:7.1} Hz {db:5.1} dB  (no keying found)"),
            }
        }
    }
    println!("\n== calibration summary (confident channels)");
    println!("speed WPM        {}", med(wpms));
    println!("jitter %         {}", med(jits));
    println!("fading dB        {}", med(qsbs));
    println!("peak/floor dB    {}  (all channels)", med(snrs));
    println!("neighbour Hz     {}", med(gaps));
    Ok(())
}
