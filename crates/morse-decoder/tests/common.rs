#![allow(dead_code)]
use morse_core::{encode, timeline, EncodeOpts, KeySpan, TimingParams};
use morse_decoder::Pcm;
use morse_synth::{render_audio, ChannelParams, ToneParams};

pub fn spans(text: &str, p: TimingParams) -> Vec<KeySpan> {
    timeline(&encode(text, EncodeOpts::default()).unwrap(), &p).unwrap()
}

pub fn render(text: &str, wpm: f32, freq: f32, snr: Option<f32>, sr: u32) -> (Pcm, Vec<KeySpan>) {
    let s = spans(text, TimingParams { wpm, ..Default::default() });
    let tone = ToneParams { freq_hz: freq, ..Default::default() };
    let ch = ChannelParams { snr_db: snr, seed: 9, ..Default::default() };
    (Pcm { sr, samples: render_audio(&s, &tone, &ch, sr, 0.5).unwrap() }, s)
}
