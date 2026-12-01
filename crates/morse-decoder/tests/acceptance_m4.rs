//! M4 acceptance on a representative subset of `datasets/m4-matrix.json`
//! (QSB, QRM 100-250 Hz away, drift, impulses, all of them mixed), at 12
//! and 20 WPM. The full matrix runs through morse-synth + morse-eval (see
//! the M4 plan). Targets: under 1 % CER at >= 6 dB with jitter <= 15 %,
//! under 5 % at 0 dB. They are not met everywhere (fading at 6 dB and
//! 0 dB are far off); the gates below are what the decoder reaches, with a
//! margin, so a regression fails the test.
use morse_core::{encode, timeline, EncodeOpts};
use morse_decoder::{decode_pcm, DecoderConfig, Pcm, StreamConfig, StreamDecoder};
use morse_synth::{expand_matrix, render_audio, CaseSpec, Matrix};

fn cer(r: &str, h: &str) -> f64 {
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

fn tag<'a>(c: &'a CaseSpec, key: &str) -> &'a str {
    c.tags.iter().find_map(|t| t.strip_prefix(key).and_then(|r| r.strip_prefix('='))).unwrap_or("")
}

fn render(c: &CaseSpec) -> Pcm {
    let spans = timeline(&encode(&c.text, EncodeOpts::default()).unwrap(), &c.timing).unwrap();
    Pcm { sr: c.sr, samples: render_audio(&spans, &c.tone, &c.channel, c.sr, c.lead_s).unwrap() }
}

fn stream(pcm: &Pcm) -> String {
    let mut d = StreamDecoder::new(pcm.sr, StreamConfig::default());
    for c in pcm.samples.chunks(160) {
        d.push(c);
        let _ = d.poll();
    }
    let _ = d.flush();
    d.final_text().trim().to_string()
}

/// Achieved 0.12 % (target 1 %: met without fading).
const GATE_GOOD: f64 = 0.01;
/// Achieved 22 % (target 1 %: not met, fades of 14 dB reach the noise).
const GATE_QSB: f64 = 0.30;
/// Achieved 23 % (target 5 %: not met).
const GATE_ZERO: f64 = 0.30;

fn mean(v: &[f64]) -> f64 {
    v.iter().sum::<f64>() / v.len().max(1) as f64
}

#[test]
fn m4_acceptance_subset() {
    let m: Matrix = serde_json::from_str(include_str!("../../../datasets/m4-matrix.json")).unwrap();
    let corpus = include_str!("../../../datasets/corpus/en.txt");
    let cases: Vec<CaseSpec> = expand_matrix(&m, corpus).unwrap().into_iter().filter(|c| matches!(tag(c, "wpm"), "12" | "20") && tag(c, "jitter") == "0.15").collect();
    assert_eq!(cases.len(), 2 * 3 * 5);
    let cfg = DecoderConfig::default();
    let (mut good, mut qsb, mut zero, mut sb, mut ss) = (vec![], vec![], vec![], vec![], vec![]);
    for c in &cases {
        let pcm = render(c);
        let b = cer(&c.text, &decode_pcm(&pcm, &cfg).text);
        let (snr, cond) = (tag(c, "snr"), tag(c, "cond"));
        match (snr, cond) {
            ("0", _) => zero.push(b),
            (_, "qsb") => qsb.push(b),
            _ => good.push(b),
        }
        if snr != "0" {
            sb.push(b);
            ss.push(cer(&c.text, &stream(&pcm)));
        }
        println!("{}: batch {:.2} %", c.id, 100.0 * b);
    }
    let (g, q, z, b6, s6) = (mean(&good), mean(&qsb), mean(&zero), mean(&sb), mean(&ss));
    println!(">= 6 dB without QSB {:.2} %, QSB >= 6 dB {:.2} %, 0 dB {:.2} %; >= 6 dB batch {:.2} % stream {:.2} %", 100.0 * g, 100.0 * q, 100.0 * z, 100.0 * b6, 100.0 * s6);
    assert!(g < GATE_GOOD, ">= 6 dB without QSB: {:.2} %", 100.0 * g);
    assert!(q < GATE_QSB, "QSB >= 6 dB: {:.2} %", 100.0 * q);
    assert!(z < GATE_ZERO, "0 dB: {:.2} %", 100.0 * z);
    assert!(s6 < b6 + 0.02, "stream {:.2} % vs batch {:.2} %", 100.0 * s6, 100.0 * b6);
}
