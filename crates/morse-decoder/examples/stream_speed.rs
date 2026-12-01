//! Streaming speed per condition, in multiples of real time by CPU time
//! (one thread, 10 ms chunks, poll after each), plus wall time and the
//! load average for context.
//!
//! cargo run --release -p morse-decoder --example stream_speed [-- --minutes 2]
use std::time::Instant;

use morse_core::{encode, timeline, EncodeOpts, TimingParams};
use morse_decoder::{decode_pcm, DecoderConfig, Pcm, StreamConfig, StreamDecoder};
use morse_synth::{render_audio, ChannelParams, FlatFading, QrmTone, ToneParams};

/// CPU time of this thread so far, seconds (`None` where not supported).
fn cpu_s() -> Option<f64> {
    #[cfg(unix)]
    {
        let mut ru: libc::rusage = unsafe { std::mem::zeroed() };
        #[cfg(target_os = "linux")]
        let who = libc::RUSAGE_THREAD;
        #[cfg(not(target_os = "linux"))]
        let who = libc::RUSAGE_SELF;
        // SAFETY: getrusage writes into the struct we own
        if unsafe { libc::getrusage(who, &mut ru) } == 0 {
            let t = |v: libc::timeval| v.tv_sec as f64 + v.tv_usec as f64 * 1e-6;
            return Some(t(ru.ru_utime) + t(ru.ru_stime));
        }
        None
    }
    #[cfg(not(unix))]
    {
        None
    }
}

fn load_avg() -> String {
    std::process::Command::new("uptime").output().ok().and_then(|o| String::from_utf8(o.stdout).ok()).map_or("n/a".into(), |s| s.trim().to_string())
}

fn main() {
    let arg = |k: &str| std::env::args().skip_while(|a| a != k).nth(1);
    let minutes: f64 = arg("--minutes").and_then(|v| v.parse().ok()).unwrap_or(2.0);
    // `--only QSB`: conditions whose name contains this
    let only = arg("--only");
    let text = "CQ TEST DE SM5XYZ SM5XYZ K THE QUICK BROWN FOX JUMPS OVER THE LAZY DOG 5NN 14 TU";
    println!("load: {}", load_avg());
    let qsb = ChannelParams { snr_db: Some(12.0), fading_depth: 0.82, fading_hz: 0.5, ..Default::default() };
    // (name, WPM, channel, clip length s, clips): long clips are mostly warm;
    // short ones (as in the M4 matrix) spend more time in the cold start
    let long = minutes * 60.0;
    let conds: Vec<(&str, f32, ChannelParams, f64, usize)> = vec![
        ("clean", 20.0, ChannelParams::default(), long, 1),
        ("12 dB", 20.0, ChannelParams { snr_db: Some(12.0), ..Default::default() }, long, 1),
        ("3 dB", 25.0, ChannelParams { snr_db: Some(3.0), ..Default::default() }, long, 1),
        ("QSB 15 dB 0.5 Hz, 12 dB", 20.0, qsb.clone(), long, 1),
        ("Rayleigh 0.5 Hz, 12 dB", 20.0, ChannelParams { snr_db: Some(12.0), flat_fading: Some(FlatFading { doppler_hz: 0.5, k_db: None }), ..Default::default() }, long, 1),
        (
            "QRM 150 Hz, 6 dB",
            22.0,
            ChannelParams { snr_db: Some(6.0), qrm: vec![QrmTone { freq_hz: 850.0, rel_db: -6.0, wpm: 18.0, text: text.repeat(8) }], ..Default::default() },
            long,
            1,
        ),
        ("clean, 20 s clips", 20.0, ChannelParams::default(), 20.0, 6),
        ("QSB 12 dB, 20 s clips", 20.0, qsb, 20.0, 6),
    ];
    let (mut audio, mut cpu, mut wall) = (0.0, 0.0, 0.0);
    println!("| condition | audio s | CPU x real time | wall x real time | CER stream % | CER batch % |\n|---|---|---|---|---|---|");
    for (name, wpm, ch, clip_s, clips) in conds.into_iter().filter(|c| only.as_ref().is_none_or(|o| c.0.contains(o.as_str()))) {
        let (mut dur, mut ce, mut el, mut cs, mut cb) = (0.0, 0.0, 0.0, 0.0, 0.0);
        for k in 0..clips {
            // about clip_s seconds of words (PARIS: 50 units per 5 characters and a space)
            let mut t = String::new();
            for w in text.split(' ').cycle().skip(3 * k) {
                if (t.len() as f64) >= wpm as f64 * 6.0 * clip_s / 60.0 * 0.85 {
                    break;
                }
                t.push_str(w);
                t.push(' ');
            }
            let s = timeline(&encode(t.trim(), EncodeOpts::default()).unwrap(), &TimingParams { wpm, ..Default::default() }).unwrap();
            let pcm = Pcm { sr: 8000, samples: render_audio(&s, &ToneParams::default(), &ChannelParams { seed: 1 + k as u64, ..ch.clone() }, 8000, 0.5).unwrap() };
            let (c0, t0) = (cpu_s(), Instant::now());
            let mut d = StreamDecoder::new(pcm.sr, StreamConfig::default());
            for c in pcm.samples.chunks(80) {
                d.push(c);
                std::hint::black_box(d.poll());
            }
            d.flush();
            el += t0.elapsed().as_secs_f64();
            ce += cpu_s().zip(c0).map_or(f64::NAN, |(a, b)| a - b);
            let batch = if std::env::var_os("STREAM_ONLY").is_some() { String::new() } else { decode_pcm(&pcm, &DecoderConfig::default()).text };
            cs += morse_decoder_cer(t.trim(), d.final_text().trim()) / clips as f64;
            cb += morse_decoder_cer(t.trim(), &batch) / clips as f64;
            dur += pcm.duration_s();
        }
        println!("| {name} | {dur:.0} | {:.0} | {:.0} | {:.2} | {:.2} |", dur / ce, dur / el, 100.0 * cs, 100.0 * cb);
        audio += dur;
        cpu += ce;
        wall += el;
    }
    println!("overall: {:.0}x real time by CPU, {:.0}x by wall clock", audio / cpu, audio / wall);
    println!("load: {}", load_avg());
}

fn morse_decoder_cer(r: &str, h: &str) -> f64 {
    let (r, h): (Vec<char>, Vec<char>) = (r.chars().collect(), h.chars().collect());
    let mut prev: Vec<usize> = (0..=h.len()).collect();
    for (i, a) in r.iter().enumerate() {
        let mut cur = vec![i + 1];
        for (j, b) in h.iter().enumerate() {
            cur.push((prev[j] + (a != b) as usize).min(prev[j + 1] + 1).min(cur[j] + 1));
        }
        prev = cur;
    }
    prev[h.len()] as f64 / r.len().max(1) as f64
}
