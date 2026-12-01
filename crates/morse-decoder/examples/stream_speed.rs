//! Streaming speed in multiples of real time (10 ms chunks, poll after each).
//!
//! cargo run --release -p morse-decoder --example stream_speed
use std::time::Instant;

use morse_core::{encode, timeline, EncodeOpts, TimingParams};
use morse_decoder::{decode_pcm, DecoderConfig, Pcm, StreamConfig, StreamDecoder};
use morse_synth::{render_audio, ChannelParams, ToneParams};

fn main() {
    let text = "CQ TEST DE SM5XYZ SM5XYZ K THE QUICK BROWN FOX JUMPS OVER THE LAZY DOG 5NN 14 TU";
    let mut total = (0.0, 0.0);
    for (wpm, snr) in [(20.0f32, Some(6.0f32)), (12.0, Some(12.0)), (30.0, Some(3.0)), (45.0, None)] {
        let mut t = String::new();
        while t.len() < wpm as usize * 12 {
            t.push_str(text);
            t.push(' ');
        }
        let s = timeline(&encode(t.trim(), EncodeOpts::default()).unwrap(), &TimingParams { wpm, ..Default::default() }).unwrap();
        let ch = ChannelParams { snr_db: snr, seed: 1, ..Default::default() };
        let pcm = Pcm { sr: 8000, samples: render_audio(&s, &ToneParams::default(), &ch, 8000, 0.5).unwrap() };
        let t0 = Instant::now();
        let mut d = StreamDecoder::new(pcm.sr, StreamConfig::default());
        for c in pcm.samples.chunks(80) {
            d.push(c);
            std::hint::black_box(d.poll());
        }
        d.flush();
        let el = t0.elapsed().as_secs_f64();
        let batch = decode_pcm(&pcm, &DecoderConfig::default()).text;
        let cer = |h: &str| morse_decoder_cer(t.trim(), h);
        println!(
            "{wpm} WPM snr {snr:?}: {:.0} s audio, stream {:.0}x real time; CER stream {:.2} % batch {:.2} %",
            pcm.duration_s(),
            pcm.duration_s() / el,
            100.0 * cer(d.final_text().trim()),
            100.0 * cer(&batch)
        );
        total.0 += pcm.duration_s();
        total.1 += el;
    }
    println!("overall {:.0}x real time", total.0 / total.1);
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
