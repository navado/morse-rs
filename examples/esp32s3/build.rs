//! Renders the test clip (8 kHz, 16-bit, 12 dB SNR, 20 WPM) into OUT_DIR so
//! the firmware embeds it; the decoder never sees the text.
use std::io::Write;

fn main() {
    embuild::espidf::sysenv::output();
    let sr = 8000u32;
    let text = "CQ CQ DE DL1ABC DL1ABC K ".repeat(2);
    let codes = morse_core::encode(&text, Default::default()).expect("encode");
    let spans = morse_core::timeline(&codes, &morse_core::TimingParams { wpm: 20.0, ..Default::default() }).expect("timeline");
    let tone = morse_synth::ToneParams::default();
    let ch = morse_synth::ChannelParams { snr_db: Some(12.0), ..Default::default() };
    let x = morse_synth::render_audio(&spans, &tone, &ch, sr, 0.5).expect("render");
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let mut f = std::fs::File::create(out.join("clip.s16")).unwrap();
    for s in x {
        f.write_all(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes()).unwrap();
    }
    std::fs::write(out.join("clip.txt"), text.trim()).unwrap();

    // key timelines of the synthetic-video benchmark: (start_s, dur_s) of
    // each key-down span, little-endian f32 pairs, one file per speed
    let vtext = "CQ CQ DE DL1ABC DL1ABC K CQ CQ DE DL1ABC DL1ABC K";
    let vcodes = morse_core::encode(vtext, Default::default()).expect("encode");
    for wpm in [8u32, 15] {
        let spans = morse_core::timeline(&vcodes, &morse_core::TimingParams { wpm: wpm as f32, ..Default::default() }).expect("timeline");
        let mut f = std::fs::File::create(out.join(format!("keys{wpm}.f32"))).unwrap();
        for s in spans.iter().filter(|s| s.on) {
            f.write_all(&(s.start_s as f32).to_le_bytes()).unwrap();
            f.write_all(&(s.dur_s as f32).to_le_bytes()).unwrap();
        }
    }
    std::fs::write(out.join("video.txt"), vtext).unwrap();
    println!("cargo:rerun-if-changed=build.rs");
}
