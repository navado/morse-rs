//! Train the M12 neural S2 (per-frame P(key down), `morse_decoder::neural`)
//! on morse-synth output only.
//!
//! train-neural [--clips 1000] [--steps 4000] [--out crates/morse-decoder/assets/neural-pkd.bin]
//!
//! Training clips use their own seeds (`TRAIN_SEED` + i, validation
//! `VALID_SEED` + i), apart from the held-out report seed (20261130), its
//! tuning seeds and the M1/M4 matrix seeds; texts are random words drawn
//! here (no corpus). Conditions per clip: 10-45 WPM, jitter 0-0.3, SNR
//! -3..20 dB (5 % without noise), QSB, QRM 80-300 Hz away, impulses, drift
//! and a carrier mistuned by up to 3 Hz, each with its own probability.
//! The baseband is taken as the decoder takes it (`baseband_tracked`).

use std::path::PathBuf;
use std::time::Instant;

use anyhow::{Context, Result};
use clap::Parser;
use morse_core::{encode, timeline, EncodeOpts, KeySpan, TimingParams};
use morse_decoder::neural::{features, Net, NN_CH, NN_DIL, NN_FRAME, NN_IN, NN_K0, NN_PARAMS};
use morse_decoder::{baseband_tracked, Pcm};
use morse_synth::{render_audio, ChannelParams, QrmTone, ToneParams};
use rand::rngs::StdRng;
use rand::{RngExt, SeedableRng};

const TRAIN_SEED: u64 = 0x4d31_3200_0000;
const VALID_SEED: u64 = 0x4d31_32ff_0000;
const INIT_SEED: u64 = 12;

#[derive(Parser)]
struct Args {
    #[arg(long, default_value_t = 1000)]
    clips: usize,
    #[arg(long, default_value_t = 60)]
    valid_clips: usize,
    #[arg(long, default_value_t = 4000)]
    steps: usize,
    /// Windows per step.
    #[arg(long, default_value_t = 32)]
    batch: usize,
    /// Frames per window.
    #[arg(long, default_value_t = 512)]
    window: usize,
    #[arg(long, default_value_t = 3e-3)]
    lr: f32,
    #[arg(long, default_value = "crates/morse-decoder/assets/neural-pkd.bin")]
    out: PathBuf,
}

struct Clip {
    x: Vec<f32>,
    y: Vec<f32>,
}

fn random_text(rng: &mut StdRng, words: usize) -> String {
    const CH: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZABCDEFGHIJKLMNOPQRSTUVWXYZEEEETTTAAOOINNS0123456789/?.=";
    (0..words.max(1)).map(|_| (0..rng.random_range(1..=7)).map(|_| CH[rng.random_range(0..CH.len())] as char).collect::<String>()).collect::<Vec<_>>().join(" ")
}

fn spans(text: &str, t: &TimingParams) -> Vec<KeySpan> {
    timeline(&encode(text, EncodeOpts::default()).expect("text encodes"), t).expect("timing")
}

fn make_clip(seed: u64) -> Clip {
    let mut rng = StdRng::seed_from_u64(seed);
    let wpm: f32 = rng.random_range(10.0..45.0);
    let secs: f32 = rng.random_range(8.0..20.0);
    let text = random_text(&mut rng, (wpm * secs / 60.0).round() as usize);
    let timing = TimingParams { wpm, jitter: rng.random_range(0.0..0.3), seed: rng.random(), ..Default::default() };
    let sp = spans(&text, &timing);
    let freq: f32 = rng.random_range(450.0..950.0);
    let tone = ToneParams { freq_hz: freq, drift_hz_per_s: if rng.random_bool(0.1) { rng.random_range(-1.5..1.5) } else { 0.0 }, ..Default::default() };
    let mut ch = ChannelParams { snr_db: if rng.random_bool(0.05) { None } else { Some(rng.random_range(-3.0..20.0)) }, seed: rng.random(), ..Default::default() };
    if rng.random_bool(0.35) {
        ch.fading_depth = rng.random_range(0.3..0.9);
        ch.fading_hz = rng.random_range(0.1..0.6);
    }
    if rng.random_bool(0.3) {
        for _ in 0..rng.random_range(1..=3) {
            let off: f32 = rng.random_range(80.0..300.0) * if rng.random() { 1.0 } else { -1.0 };
            ch.qrm.push(QrmTone { freq_hz: freq + off, rel_db: rng.random_range(-12.0..0.0), wpm: rng.random_range(12.0..35.0), text: random_text(&mut rng, 30) });
        }
    }
    if rng.random_bool(0.25) {
        ch.impulse_rate_hz = rng.random_range(0.5..3.0);
    }
    let lead = 0.5f32;
    let pcm = Pcm { sr: 8000, samples: render_audio(&sp, &tone, &ch, 8000, lead).expect("render") };
    let (bb, _) = baseband_tracked(&pcm, freq + rng.random_range(-3.0..3.0));
    let x = features(&bb);
    let nf = x.len() / NN_IN;
    // fraction of each frame the key is down
    let dt = NN_FRAME as f64 / bb.rate_hz;
    let mut y = vec![0.0f32; nf];
    for s in sp.iter().filter(|s| s.on) {
        let (a, b) = (s.start_s + lead as f64, s.start_s + s.dur_s + lead as f64);
        let (fa, fb) = (((a - bb.start_s) / dt).floor().max(0.0) as usize, (((b - bb.start_s) / dt).ceil() as usize).min(nf));
        for (j, yj) in y.iter_mut().enumerate().take(fb).skip(fa) {
            let (t0, t1) = (bb.start_s + j as f64 * dt, bb.start_s + (j + 1) as f64 * dt);
            *yj += ((b.min(t1) - a.max(t0)).max(0.0) / dt) as f32;
        }
    }
    Clip { x, y }
}

/// `conv` backward: accumulates `dw`, `db` and (if given) `dx`.
#[allow(clippy::too_many_arguments)]
fn conv_back(x: &[f32], cin: usize, w: &[f32], cout: usize, k: usize, d: usize, dy: &[f32], dw: &mut [f32], db: &mut [f32], mut dx: Option<&mut [f32]>) {
    let n = x.len() / cin;
    let half = (k / 2) as isize;
    for t in 0..n {
        let g = &dy[t * cout..(t + 1) * cout];
        for (o, &go) in g.iter().enumerate() {
            db[o] += go;
        }
        for kk in 0..k {
            let s = t as isize + (kk as isize - half) * d as isize;
            if s < 0 || s >= n as isize {
                continue;
            }
            let s = s as usize;
            for (o, &go) in g.iter().enumerate() {
                if go == 0.0 {
                    continue;
                }
                let base = (o * k + kk) * cin;
                let xs = &x[s * cin..(s + 1) * cin];
                for (dwv, xv) in dw[base..base + cin].iter_mut().zip(xs) {
                    *dwv += go * xv;
                }
                if let Some(dx) = dx.as_deref_mut() {
                    for (dxv, wv) in dx[s * cin..(s + 1) * cin].iter_mut().zip(&w[base..base + cin]) {
                        *dxv += go * wv;
                    }
                }
            }
        }
    }
}

/// Loss (summed BCE) and gradient (into `g`, file order) of one window.
fn grad(net: &Net, x: &[f32], y: &[f32], g: &mut Net) -> f64 {
    let a = net.forward(x);
    let n = y.len();
    let mut loss = 0.0f64;
    let mut dh = vec![0.0f32; n * NN_CH];
    let last = a.h.last().expect("layers");
    for t in 0..n {
        let z = a.logit[t];
        let p = 1.0 / (1.0 + (-z).exp());
        loss += (z.max(0.0) - z * y[t] + (1.0 + (-z.abs()).exp()).ln()) as f64;
        let dz = p - y[t];
        g.bo += dz;
        for c in 0..NN_CH {
            g.wo[c] += dz * last[t * NN_CH + c];
            dh[t * NN_CH + c] = dz * net.wo[c];
        }
    }
    for l in (0..NN_DIL.len()).rev() {
        let (hin, hout) = (&a.h[l], &a.h[l + 1]);
        let dpre: Vec<f32> = dh.iter().zip(hout.iter().zip(hin)).map(|(d, (o, i))| if o - i > 0.0 { *d } else { 0.0 }).collect();
        let mut dprev = dh.clone();
        let (gw, gb) = &mut g.layers[l];
        conv_back(hin, NN_CH, &net.layers[l].0, NN_CH, 3, NN_DIL[l], &dpre, gw, gb, Some(&mut dprev));
        dh = dprev;
    }
    let dpre: Vec<f32> = dh.iter().zip(&a.h[0]).map(|(d, h)| if *h > 0.0 { *d } else { 0.0 }).collect();
    conv_back(x, NN_IN, &net.w0, NN_CH, NN_K0, 1, &dpre, &mut g.w0, &mut g.b0, None);
    loss
}

fn init(rng: &mut StdRng) -> Net {
    let mut net = Net::zeros();
    let mut gauss = |s: f32| -> f32 {
        let (u1, u2): (f32, f32) = (rng.random::<f32>().max(1e-9), rng.random());
        s * (-2.0 * u1.ln()).sqrt() * (2.0 * std::f32::consts::PI * u2).cos()
    };
    let s0 = (2.0 / (NN_IN * NN_K0) as f32).sqrt();
    net.w0.iter_mut().for_each(|w| *w = gauss(s0));
    let s1 = 0.5 * (2.0 / (NN_CH * 3) as f32).sqrt();
    for (w, _) in &mut net.layers {
        w.iter_mut().for_each(|v| *v = gauss(s1));
    }
    let so = (1.0 / NN_CH as f32).sqrt();
    net.wo.iter_mut().for_each(|w| *w = gauss(so));
    net
}

fn eval(net: &Net, clips: &[Clip]) -> (f64, f64) {
    let (mut loss, mut err, mut n) = (0.0, 0.0, 0usize);
    for c in clips {
        let z = net.forward(&c.x).logit;
        for (z, y) in z.iter().zip(&c.y) {
            loss += (z.max(0.0) - z * y + (1.0 + (-z.abs()).exp()).ln()) as f64;
            err += ((*z > 0.0) as u8 as f32 - y).abs() as f64;
            n += 1;
        }
    }
    (loss / n as f64, err / n as f64)
}

fn par<T: Send>(n: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let k = std::thread::available_parallelism().map_or(4, |n| n.get()).min(n.max(1));
    let f = &f;
    std::thread::scope(|s| {
        let hs: Vec<_> = (0..k).map(|w| s.spawn(move || (w..n).step_by(k).map(|i| (i, f(i))).collect::<Vec<_>>())).collect();
        let mut all: Vec<(usize, T)> = hs.into_iter().flat_map(|h| h.join().expect("worker")).collect();
        all.sort_by_key(|p| p.0);
        all.into_iter().map(|p| p.1).collect()
    })
}

fn main() -> Result<()> {
    let a = Args::parse();
    let t0 = Instant::now();
    let train = par(a.clips, |i| make_clip(TRAIN_SEED + i as u64));
    let valid = par(a.valid_clips, |i| make_clip(VALID_SEED + i as u64));
    let frames: usize = train.iter().map(|c| c.y.len()).sum();
    eprintln!(
        "{} training clips ({:.0} s of audio), {} validation; generated in {:.1} s",
        train.len(),
        frames as f64 * NN_FRAME as f64 / 1000.0,
        valid.len(),
        t0.elapsed().as_secs_f64()
    );
    let mut rng = StdRng::seed_from_u64(INIT_SEED);
    let mut net = init(&mut rng);
    let (mut m, mut v) = (vec![0.0f32; NN_PARAMS], vec![0.0f32; NN_PARAMS]);
    let (b1, b2, eps) = (0.9f32, 0.999f32, 1e-8f32);
    let t1 = Instant::now();
    let mut best: Option<(f64, Net)> = None;
    for step in 0..a.steps {
        // windows: (clip, start)
        let picks: Vec<(usize, usize)> = (0..a.batch)
            .map(|_| {
                let c = rng.random_range(0..train.len());
                let n = train[c].y.len();
                (c, if n > a.window { rng.random_range(0..n - a.window) } else { 0 })
            })
            .collect();
        let parts = par(picks.len(), |i| {
            let (c, s) = picks[i];
            let e = (s + a.window).min(train[c].y.len());
            let mut g = Net::zeros();
            let l = grad(&net, &train[c].x[s * NN_IN..e * NN_IN], &train[c].y[s..e], &mut g);
            (l, e - s, g.params())
        });
        let total: usize = parts.iter().map(|p| p.1).sum();
        let mut gsum = vec![0.0f32; NN_PARAMS];
        let mut loss = 0.0;
        for (l, _, g) in &parts {
            loss += l;
            gsum.iter_mut().zip(g).for_each(|(a, b)| *a += b);
        }
        let scale = 1.0 / total.max(1) as f32;
        let lr = a.lr * 0.5 * (1.0 + (std::f32::consts::PI * step as f32 / a.steps as f32).cos());
        let tt = step as i32 + 1;
        let mut p = net.params();
        for i in 0..NN_PARAMS {
            let g = gsum[i] * scale;
            m[i] = b1 * m[i] + (1.0 - b1) * g;
            v[i] = b2 * v[i] + (1.0 - b2) * g * g;
            let mh = m[i] / (1.0 - b1.powi(tt));
            let vh = v[i] / (1.0 - b2.powi(tt));
            p[i] -= lr * mh / (vh.sqrt() + eps);
        }
        net = Net::from_params(&p).context("params")?;
        if (step + 1) % 250 == 0 || step + 1 == a.steps {
            let (vl, ve) = eval(&net, &valid);
            eprintln!(
                "step {:>5}: train loss {:.4}, valid loss {:.4}, valid frame error {:.2} % ({:.0} s)",
                step + 1,
                loss / total as f64,
                vl,
                100.0 * ve,
                t1.elapsed().as_secs_f64()
            );
            if best.as_ref().is_none_or(|b| vl < b.0) {
                best = Some((vl, net.clone()));
            }
        }
    }
    let (vl, best) = best.context("no evaluation")?;
    std::fs::write(&a.out, best.to_bytes())?;
    eprintln!(
        "wrote {} ({} parameters, {} bytes), best valid loss {:.4}; training {:.1} s, total {:.1} s",
        a.out.display(),
        NN_PARAMS,
        8 + 4 * NN_PARAMS,
        vl,
        t1.elapsed().as_secs_f64(),
        t0.elapsed().as_secs_f64()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gradient_matches_finite_differences() {
        let mut rng = StdRng::seed_from_u64(3);
        let mut net = init(&mut rng);
        net.b0.iter_mut().for_each(|b| *b = 0.1);
        let n = 80;
        let x: Vec<f32> = (0..n * NN_IN).map(|_| rng.random_range(-2.0..2.0)).collect();
        let y: Vec<f32> = (0..n).map(|_| rng.random_range(0.0..1.0)).collect();
        let mut g = Net::zeros();
        grad(&net, &x, &y, &mut g);
        let (p, gp) = (net.params(), g.params());
        let loss = |p: &[f32]| -> f64 {
            let z = Net::from_params(p).unwrap().forward(&x).logit;
            z.iter().zip(&y).map(|(z, y)| (z.max(0.0) - z * y + (1.0 + (-z.abs()).exp()).ln()) as f64).sum()
        };
        let (mut checked, mut ok) = (0, 0);
        for i in (0..NN_PARAMS).step_by(37).chain([NN_PARAMS - 1]) {
            let h = 1e-3f32;
            let (mut a, mut b) = (p.clone(), p.clone());
            a[i] += h;
            b[i] -= h;
            let num = (loss(&a) - loss(&b)) / (2.0 * h as f64);
            let tol = 0.05 * num.abs().max(gp[i].abs() as f64) + 0.02;
            if (num - gp[i] as f64).abs() < tol {
                ok += 1;
            } else {
                eprintln!("param {i}: numeric {num}, analytic {}", gp[i]);
            }
            checked += 1;
        }
        // ReLU kinks make a few central differences wrong; a bug makes most
        assert!(checked > 100 && ok as f64 >= 0.95 * checked as f64, "{ok} of {checked}");
    }
}
