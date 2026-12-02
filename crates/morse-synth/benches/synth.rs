use criterion::{criterion_group, criterion_main, Criterion};
use morse_core::{encode, timeline, EncodeOpts, TimingParams};
use morse_synth::{render_audio, render_frames, ChannelParams, ToneParams, VideoParams};
use std::hint::black_box;

fn spans_60s() -> Vec<morse_core::KeySpan> {
    // 20 WPM, 20 x "PARIS " = 60 s
    let text = "PARIS ".repeat(20);
    timeline(&encode(&text, EncodeOpts::default()).unwrap(), &TimingParams { jitter: 0.1, ..Default::default() }).unwrap()
}

fn bench(c: &mut Criterion) {
    let s = spans_60s();
    let ch = ChannelParams { snr_db: Some(0.0), fading_depth: 0.3, fading_hz: 0.2, seed: 1, ..Default::default() };
    c.bench_function("render_audio_60s", |b| b.iter(|| render_audio(black_box(&s), &ToneParams::default(), &ch, 8000, 0.0).unwrap()));
    let v = VideoParams { noise_std: 2.0, ..Default::default() };
    c.bench_function("render_video_60s_160x120_30fps", |b| b.iter(|| render_frames(black_box(&s), &v, 0.0).unwrap()));
}

criterion_group! { name = benches; config = Criterion::default().sample_size(10); targets = bench }
criterion_main!(benches);
