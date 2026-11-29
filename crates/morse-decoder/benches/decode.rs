use criterion::{black_box, criterion_group, criterion_main, Criterion};
use morse_core::{encode, timeline, EncodeOpts, TimingParams};
use morse_decoder::{decode_pcm, DecoderConfig, Pcm};
use morse_synth::{render_audio, ChannelParams, ToneParams};

fn bench(c: &mut Criterion) {
    let text = "PARIS ".repeat(20); // 60 s at 20 WPM
    let s = timeline(&encode(&text, EncodeOpts::default()).unwrap(), &TimingParams::default()).unwrap();
    let ch = ChannelParams { snr_db: Some(6.0), seed: 1, ..Default::default() };
    let pcm = Pcm { sr: 8000, samples: render_audio(&s, &ToneParams::default(), &ch, 8000, 0.0).unwrap() };
    assert_eq!(decode_pcm(&pcm, &DecoderConfig::default()).text, text.trim());
    c.bench_function("decode_60s_20wpm_snr6", |b| b.iter(|| decode_pcm(black_box(&pcm), &DecoderConfig::default())));
}

criterion_group! { name = benches; config = Criterion::default().sample_size(10); targets = bench }
criterion_main!(benches);
