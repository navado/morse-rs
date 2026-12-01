//! The library example from the README: batch-decode a WAV file, then feed
//! the same audio through the streaming decoder in 20 ms chunks.
//!
//! cargo run --release -p morse-decoder --example quickstart -- clip.wav
use std::path::Path;

use morse_decoder::{decode_file, read_wav, DecoderConfig, StreamConfig, StreamDecoder, StreamEvent};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).ok_or("usage: quickstart FILE.wav")?;

    // batch: the whole file at once
    let r = decode_file(Path::new(&path), &DecoderConfig::default())?;
    println!("{} ({:?}, {:.1} WPM, carrier {:.0} Hz)", r.text, r.status, r.wpm.unwrap_or(0.0), r.carrier_hz.unwrap_or(0.0));

    // streaming: any chunk size, events as they become known
    let pcm = read_wav(Path::new(&path))?;
    let mut s = StreamDecoder::new(pcm.sr, StreamConfig::default());
    for chunk in pcm.samples.chunks(pcm.sr as usize / 50) {
        s.push(chunk);
        for ev in s.poll() {
            if let StreamEvent::Final { text, .. } = ev {
                print!("{text}");
            }
        }
    }
    for ev in s.flush() {
        if let StreamEvent::Final { text, .. } = ev {
            print!("{text}");
        }
    }
    println!();
    Ok(())
}
