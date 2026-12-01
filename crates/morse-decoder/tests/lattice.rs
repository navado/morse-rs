mod common;
use common::{render, spans};
use morse_core::{KeySpan, TimingParams};
use morse_decoder::{decode_lattice, decode_pcm, estimate, tokens, DecoderConfig, DurationModel, KeyEvent, LatticeConfig, Pcm, Prior};
use morse_synth::{render_audio, ChannelParams, ToneParams};

fn events(s: &[KeySpan]) -> Vec<KeyEvent> {
    s.iter().map(|k| KeyEvent { on: k.on, start_s: k.start_s, dur_s: k.dur_s }).collect()
}

fn text(t: &[morse_decoder::Token]) -> String {
    t.iter().map(|t| t.text.as_str()).collect()
}

fn lev(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for i in 1..=a.len() {
        let mut cur = vec![i; b.len() + 1];
        for j in 1..=b.len() {
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + (a[i - 1] != b[j - 1]) as usize);
        }
        prev = cur;
    }
    prev[b.len()]
}

// Texts for these tests are written here, not taken from the test corpus.
const TEXTS: &[&str] = &[
    "THE QUICK BROWN FOX JUMPS OVER THE LAZY DOG NEAR THE RIVER BANK",
    "MEET ME AT THE OLD BRIDGE AFTER SUNSET AND BRING THE MAPS",
    "CQ CQ DE PA3XYZ PA3XYZ PSE K",
    "UR RST 579 NAME PIET QTH UTRECHT HW CPY",
    "TU 5NN 15 TEST OK1ABC",
    "SHIPS IN THE HARBOUR WAIT FOR THE TIDE TO TURN TONIGHT",
];

#[test]
fn duration_model_learns_the_jitter_and_moves_the_boundaries() {
    let s = spans(&TEXTS[..2].join(" "), TimingParams { wpm: 20.0, jitter: 0.15, seed: 3, ..Default::default() });
    let ev = events(&s);
    let est = estimate(&ev).unwrap();
    let m = DurationModel::fit(&ev, &est);
    assert!((0.08..=0.25).contains(&m.rel_space) && (0.08..=0.25).contains(&m.rel_mark), "{m:?}");
    let u = est.dit_s;
    // with 15 % spread a 1.7-unit space is far likelier a character gap
    let ll = m.space_ll(1.7 * u);
    assert!(ll[1] > ll[0], "{ll:?}");
    let ml = m.mark_ll(1.7 * u);
    assert!(ml[1] > ml[0], "{ml:?}");
}

#[test]
fn without_prior_or_jitter_the_lattice_equals_the_thresholds() {
    for (i, t) in TEXTS.iter().enumerate() {
        let ev = events(&spans(t, TimingParams { wpm: 15.0 + 5.0 * i as f32, ..Default::default() }));
        let est = estimate(&ev).unwrap();
        let hard = text(&tokens(&ev, &est, true));
        let lat = text(&decode_lattice(&ev, &est, None, LatticeConfig::default(), true));
        assert_eq!(lat, hard);
        assert_eq!(lat, *t);
    }
}

#[test]
fn jitter_15_percent_decodes_under_1_percent_clean_and_at_12_db() {
    let (mut err, mut n) = (0usize, 0usize);
    for (i, t) in TEXTS.iter().enumerate() {
        for (j, wpm) in [15.0f32, 25.0, 35.0].into_iter().enumerate() {
            for snr in [None, Some(12.0)] {
                let seed = (i * 7 + j) as u64 + 100;
                let s = spans(t, TimingParams { wpm, jitter: 0.15, seed, ..Default::default() });
                let ch = ChannelParams { snr_db: snr, seed: seed ^ 0x55, ..Default::default() };
                let pcm = Pcm { sr: 8000, samples: render_audio(&s, &ToneParams::default(), &ch, 8000, 0.5).unwrap() };
                let got = decode_pcm(&pcm, &DecoderConfig::default()).text;
                err += lev(&got, t);
                n += t.len();
            }
        }
    }
    let cer = err as f64 / n as f64;
    assert!(cer < 0.01, "CER {:.2} %", 100.0 * cer);
}

#[test]
fn prior_prefers_test_over_tedt() {
    let p = Prior::builtin().expect("prior asset present");
    let score = |s: &str| {
        let sy: Vec<usize> = std::iter::once(' ').chain(std::iter::once(' ')).chain(s.chars()).map(morse_decoder::sym).collect();
        sy.windows(3).map(|w| p.logp(w[0], w[1], w[2]) as f64).sum::<f64>()
    };
    assert!(score("CQ TEST") > score("CQ TEDT") + 3.0);
    assert!(score("5NN 14 TU") > score("5NN 14 TA"));
}

#[test]
fn ambiguous_timing_is_resolved_by_the_prior() {
    // "CQ TEST" four times with 15 % jitter; in the last TEST the first
    // element of S lasts 1.6 units: by timing alone a dah (D, giving TEDT)
    let t = "CQ TEST CQ TEST CQ TEST CQ TEST";
    let p = TimingParams { wpm: 25.0, jitter: 0.15, seed: 11, ..Default::default() };
    let mut ev = events(&spans(t, p));
    let u = 1.2 / 25.0;
    let marks: Vec<usize> = ev.iter().enumerate().filter(|(_, e)| e.on).map(|(i, _)| i).collect();
    let s_first = marks[marks.len() - 4];
    ev[s_first].dur_s = 1.6 * u;
    let mut t0 = 0.0;
    for e in &mut ev {
        e.start_s = t0;
        t0 += e.dur_s;
    }
    let est = estimate(&ev).unwrap();
    let no_prior = text(&decode_lattice(&ev, &est, None, LatticeConfig::default(), true));
    assert!(no_prior.ends_with("TEDT"), "{no_prior}");
    let with = text(&decode_lattice(&ev, &est, Prior::builtin(), LatticeConfig { lm_weight: 1.0, ..Default::default() }, true));
    assert_eq!(with, t);
}

#[test]
fn cut_numbers_are_left_as_sent() {
    for t in ["TU 5NN A4 TEST", "5NN 1T TU", "R 5NN N TU"] {
        let (pcm, _) = render(t, 32.0, 700.0, Some(20.0), 8000);
        assert_eq!(decode_pcm(&pcm, &DecoderConfig::default()).text, t);
    }
}

#[test]
fn word_gaps_shorter_than_the_estimates_word_threshold_still_split_words() {
    // Contest operators often send word gaps of 5-6 units. When the
    // estimate's word threshold sits higher (here 7 units, as when longer
    // pauses set it), the duration model must still read them as word gaps:
    // a floor tied to the threshold merged call signs into one token.
    let t = "CQ TEST DL1ABC DL1ABC TEST 5NN 14 TU";
    let u = 1.2 / 30.0;
    let mut ev = events(&spans(t, TimingParams { wpm: 30.0, ..Default::default() }));
    for e in ev.iter_mut().filter(|e| !e.on && e.dur_s > 5.0 * u) {
        e.dur_s = 5.5 * u;
    }
    let mut t0 = 0.0;
    for e in &mut ev {
        e.start_s = t0;
        t0 += e.dur_s;
    }
    let est = morse_decoder::TimingEstimate { word_split_s: 7.0 * u, ..estimate(&ev).unwrap() };
    for prior in [None, Prior::builtin()] {
        let cfg = LatticeConfig { lm_weight: 1.0, ..Default::default() };
        assert_eq!(text(&decode_lattice(&ev, &est, prior, cfg, true)), t);
    }
}

/// White noise with a deterministic generator.
fn white_noise(secs: f64, seed: u64) -> Pcm {
    let mut s = seed;
    let mut next = move || {
        s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((s >> 33) as f64 / (1u64 << 31) as f64) as f32
    };
    let n = (secs * 8000.0) as usize;
    let samples = (0..n)
        .map(|_| {
            let (u1, u2) = (next().max(1e-7), next());
            0.1 * (-2.0 * u1.ln()).sqrt() * (2.0 * std::f32::consts::PI * u2).cos()
        })
        .collect();
    Pcm { sr: 8000, samples }
}

#[test]
fn decoding_the_same_noisy_input_twice_gives_the_same_text() {
    // Many equal scores arise without a prior; the beam must break ties the
    // same way every time (it once iterated a randomly seeded hash map).
    let pcm = white_noise(60.0, 3);
    let cfg = DecoderConfig { emit_low_confidence: true, ..Default::default() };
    let a = morse_decoder::analyse(&morse_decoder::baseband(&pcm, 700.0), &cfg, None, false).expect("events in noise");
    for lm_weight in [0.0, 1.0] {
        let c = DecoderConfig { lm_weight, ..cfg };
        let first = text(&morse_decoder::read_tokens(&a, &c, true));
        assert!(!first.trim().is_empty());
        for _ in 0..40 {
            assert_eq!(text(&morse_decoder::read_tokens(&a, &c, true)), first);
        }
    }
}

/// A dah split by a short dip (a fade or noise) reads as two dits; with the
/// soft detector's evidence saying the dip is weak, the lattice bridges it.
/// A confident gap of the same length is left alone.
#[test]
fn weak_dip_inside_a_dah_is_bridged_with_soft_evidence() {
    use morse_decoder::decode_lattice_soft;
    let text = "TEST TEST TEST MOM";
    let s = spans(text, TimingParams { wpm: 20.0, ..Default::default() });
    let mut ev = events(&s);
    let u = 0.06;
    // split the first dah of the last "M": [1.3u on, 0.4u off, 1.3u on]
    let k = ev.iter().rposition(|e| e.on && e.dur_s > 2.0 * u).unwrap() - 2; // first dah of the final M
    assert!(ev[k].on && ev[k].dur_s > 2.0 * u);
    let d = ev[k];
    let parts = [
        KeyEvent { on: true, start_s: d.start_s, dur_s: 1.3 * u },
        KeyEvent { on: false, start_s: d.start_s + 1.3 * u, dur_s: 0.4 * u },
        KeyEvent { on: true, start_s: d.start_s + 1.7 * u, dur_s: d.dur_s - 1.7 * u },
    ];
    ev.splice(k..=k, parts);
    let est = estimate(&ev).unwrap();
    let model = DurationModel::fit(&ev, &est);
    let cfg = LatticeConfig { flip_base: Some(-3.0), ..Default::default() };
    let read = |evidence: &[f32]| text_of(&decode_lattice_soft(&ev, Some(evidence), &model, None, cfg, true, 1)[0].tokens);
    // strong evidence everywhere: the dip is a real gap
    let mut evd: Vec<f32> = ev.iter().map(|e| if e.on { 20.0 } else { -20.0 }).collect();
    assert_ne!(read(&evd), text);
    // the dip barely below the mark level: bridged
    evd[k + 1] = -0.2;
    assert_eq!(read(&evd), text);
    // flips off: as detected
    let off = LatticeConfig { flip_base: None, ..cfg };
    assert_ne!(text_of(&decode_lattice_soft(&ev, Some(&evd), &model, None, off, true, 1)[0].tokens), text);
}

fn text_of(t: &[morse_decoder::Token]) -> String {
    text(t)
}
