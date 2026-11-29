//! Print what each stage sees for one WAV file: `cargo run --example trace -- FILE`.
use morse_decoder::*;

fn main() {
    let path = std::env::args().nth(1).expect("wav path");
    let pcm = read_wav(std::path::Path::new(&path)).unwrap();
    let c = find_carrier(&pcm).unwrap();
    println!("carrier {:.1} Hz, peak {:.1} dB (thr {:.1})", c.freq_hz, c.peak_db, c.threshold_db);
    for smooth in [0.005f32, 0.015, 0.03] {
        let env = envelope(&pcm, c.freq_hz, smooth);
        let mut v = env.values.clone();
        v.sort_by(|a, b| a.total_cmp(b));
        let p = |q: f64| v[((v.len() - 1) as f64 * q) as usize];
        let ev = merge_glitches(&detect(&env), 0.004);
        let marks = ev.iter().filter(|e| e.on).count();
        let est = estimate(&ev);
        println!("smooth {:>5.3}: p20 {:.3} p50 {:.3} p80 {:.3} p98 {:.3} | marks {marks} | est {:?}", smooth, p(0.2), p(0.5), p(0.8), p(0.98), est.map(|e| (e.wpm, e.dit_s)));
    }
}
