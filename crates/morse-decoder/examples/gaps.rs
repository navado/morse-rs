//! Print the measured gaps (in dit units) of one channel of a recording.
//! cargo run --release -p morse-decoder --example gaps -- FILE.wav TONE_HZ
use morse_decoder::{analyse, baseband, read_wav, DecoderConfig};

fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let pcm = read_wav(std::path::Path::new(&a[1]))?;
    let f: f32 = a[2].parse()?;
    let an = analyse(&baseband(&pcm, f), &DecoderConfig::default(), None, false).expect("keying");
    let u = an.est.dit_s;
    println!("wpm {:.1}  char split {:.2} u  word split {:.2} u", an.est.wpm, an.est.char_split_s / u, an.est.word_split_s / u);
    let first = an.events.iter().position(|e| e.on).unwrap();
    let last = an.events.iter().rposition(|e| e.on).unwrap();
    let mut gaps: Vec<f64> = an.events[first..last].iter().filter(|e| !e.on).map(|e| e.dur_s / u).filter(|g| *g > 2.0).collect();
    gaps.sort_by(|a, b| a.total_cmp(b));
    let mut hist = [0usize; 16];
    for g in &gaps {
        hist[((g * 2.0) as usize).min(15)] += 1;
    }
    for (i, n) in hist.iter().enumerate().skip(4) {
        println!("{:4.1}-{:4.1} u {}", i as f64 / 2.0, (i + 1) as f64 / 2.0, "#".repeat(*n));
    }
    Ok(())
}
