use criterion::{criterion_group, criterion_main, Criterion};
use morse_core::{encode, timeline, EncodeOpts, TimingParams};
use morse_decoder::{decode_pcm, DecoderConfig, Pcm, StreamConfig, StreamDecoder};
use morse_synth::{render_audio, ChannelParams, ToneParams};
use std::hint::black_box;

fn bench(c: &mut Criterion) {
    let text = "PARIS ".repeat(20); // 60 s at 20 WPM
    let s = timeline(&encode(&text, EncodeOpts::default()).unwrap(), &TimingParams::default()).unwrap();
    let ch = ChannelParams { snr_db: Some(6.0), seed: 1, ..Default::default() };
    let pcm = Pcm { sr: 8000, samples: render_audio(&s, &ToneParams::default(), &ch, 8000, 0.5).unwrap() };
    assert_eq!(decode_pcm(&pcm, &DecoderConfig::default()).text, text.trim());
    c.bench_function("decode_60s_20wpm_snr6", |b| b.iter(|| decode_pcm(black_box(&pcm), &DecoderConfig::default())));
    let stream = |pcm: &Pcm| {
        let mut d = StreamDecoder::new(pcm.sr, StreamConfig::default());
        for ch in pcm.samples.chunks(80) {
            d.push(ch);
            black_box(d.poll());
        }
        d.flush();
        d.final_text().to_string()
    };
    assert_eq!(stream(&pcm), text.trim());
    c.bench_function("stream_60s_20wpm_snr6_10ms", |b| b.iter(|| stream(black_box(&pcm))));
}

criterion_group! { name = benches; config = Criterion::default().sample_size(10); targets = bench }
criterion_main!(benches);
