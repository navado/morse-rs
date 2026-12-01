//! Code packs (M11): token scoring in the beam, meanings in the output,
//! cut numbers kept as sent, layering over a non-English pack, streaming.

use morse_core::{encode, encode_with, timeline, CodeTable, EncodeOpts, TimingParams};
use morse_decoder::{decode_pcm, register_pack, ActiveCodes, ActivePacks, DecoderConfig, Pack, Pcm, StreamConfig, StreamDecoder, StreamEvent};
use morse_synth::{render_audio, ChannelParams, ToneParams};

fn render(els: &[morse_core::Element], wpm: f32, snr: Option<f32>, seed: u64) -> Pcm {
    let spans = timeline(els, &TimingParams { wpm, seed, ..Default::default() }).unwrap();
    let ch = ChannelParams { snr_db: snr, seed, ..Default::default() };
    Pcm { sr: 8000, samples: render_audio(&spans, &ToneParams::default(), &ch, 8000, 0.5).unwrap() }
}

fn latin(text: &str, snr: Option<f32>) -> Pcm {
    render(&encode(text, EncodeOpts::default()).unwrap(), 25.0, snr, 7)
}

fn ham() -> DecoderConfig {
    DecoderConfig { codes: ActiveCodes::from_ids(&["ham"]).unwrap(), ..Default::default() }
}

#[test]
fn meanings_and_countries_in_the_output() {
    let r = decode_pcm(&latin("CQ TEST DL1ABC QRZ? OH8X 5NN A4 TU 73", Some(12.0)), &ham());
    assert_eq!(r.text, "CQ TEST DL1ABC QRZ? OH8X 5NN A4 TU 73");
    let find = |w: &str| r.tokens.iter().find(|t| t.text == w).unwrap_or_else(|| panic!("{w} not recognised: {:?}", r.tokens));
    let dl = find("DL1ABC");
    assert_eq!((dl.pack.as_str(), dl.kind.as_str(), dl.value.as_deref()), ("callsign", "callsign", Some("Germany")));
    assert!(dl.start_s > 0.5 && dl.end_s > dl.start_s, "{dl:?}");
    assert_eq!(find("OH8X").value.as_deref(), Some("Finland"));
    let q = find("QRZ?");
    assert_eq!((q.pack.as_str(), q.kind.as_str()), ("ham-q", "q-question"));
    assert_eq!(q.meaning, "Who is calling me?");
    assert_eq!(find("TU").kind, "abbreviation");
    assert!(find("73").meaning.contains("regards"));
    // in time order, one per recognised word
    assert!(r.tokens.windows(2).all(|w| w[0].start_s < w[1].start_s));
    let j = serde_json::to_string(&r).unwrap();
    assert!(j.contains(r#""tokens":["#), "{j}");
}

#[test]
fn cut_numbers_stay_as_sent() {
    for w in [2.0, 8.0] {
        let cfg = DecoderConfig { code_weight: w, ..ham() };
        let r = decode_pcm(&latin("UA9CDC 5NN A4 TU EA8RM 5NN TT1 TU", Some(12.0)), &cfg);
        assert_eq!(r.text, "UA9CDC 5NN A4 TU EA8RM 5NN TT1 TU", "weight {w}");
        let v: Vec<(&str, Option<&str>)> = r.tokens.iter().filter(|t| t.kind == "number" || t.kind == "report").map(|t| (t.text.as_str(), t.value.as_deref())).collect();
        assert_eq!(v, [("5NN", Some("599")), ("A4", Some("14")), ("5NN", Some("599")), ("TT1", Some("001"))]);
    }
}

#[test]
fn default_config_has_no_codes_and_no_tokens() {
    let cfg = DecoderConfig::default();
    assert!(cfg.codes.is_empty());
    let r = decode_pcm(&latin("QRZ? DL1ABC", None), &cfg);
    assert_eq!(r.text, "QRZ? DL1ABC");
    assert!(r.tokens.is_empty());
    assert!(!serde_json::to_string(&r).unwrap().contains("tokens"));
    // the setting serialises by id and comes back
    let c = ham();
    let j = serde_json::to_string(&c).unwrap();
    assert!(j.contains(r#""codes":["ham-q","ham-abbr","callsign","contest"]"#), "{j}");
    assert_eq!(serde_json::from_str::<DecoderConfig>(&j).unwrap(), c);
}

#[test]
fn several_packs_layer_and_weight_zero_only_annotates() {
    let pcm = latin("QTH QNH ZUJ SOS", None);
    let cfg = DecoderConfig { codes: ActiveCodes::from_ids(&["ham-q", "aviation", "z-codes", "maritime"]).unwrap(), code_weight: 0.0, ..Default::default() };
    let r = decode_pcm(&pcm, &cfg);
    assert_eq!(r.text, decode_pcm(&pcm, &DecoderConfig::default()).text);
    let packs: Vec<&str> = r.tokens.iter().map(|t| t.pack.as_str()).collect();
    assert_eq!(packs, ["ham-q", "aviation", "z-codes", "maritime"]);
}

#[test]
fn code_bonus_recovers_a_q_code_in_noise() {
    // over several noisy renderings, the packs never lose a Q code the plain decoder reads
    let (mut base, mut with) = (0, 0);
    for seed in 0..12u64 {
        let pcm = render(&encode("QRZ? QSL QTH QRS QSY", EncodeOpts::default()).unwrap(), 30.0, Some(3.0), 100 + seed);
        let words = |t: &str| t.split_whitespace().filter(|w| ["QRZ?", "QSL", "QTH", "QRS", "QSY"].contains(w)).count();
        base += words(&decode_pcm(&pcm, &DecoderConfig::default()).text);
        with += words(&decode_pcm(&pcm, &ham()).text);
    }
    assert!(with >= base, "with codes {with}, without {base}");
}

#[test]
fn shch_codes_over_the_russian_pack() {
    register_pack(Pack::from_bytes(include_bytes!("../../../packs/ru.mpk")).unwrap());
    let ru = CodeTable::builtin("cyrillic-ru").unwrap();
    let els = encode_with("ЩРЗ? ПРИВЕТ ЩТХ МОСКВА", &ru, None, false).unwrap();
    let cfg = DecoderConfig { packs: ActivePacks::from_ids(&["ru"]).unwrap(), codes: ActiveCodes::from_ids(&["ru-shch"]).unwrap(), ..Default::default() };
    let r = decode_pcm(&render(&els, 20.0, None, 3), &cfg);
    assert_eq!(r.text, "ЩРЗ? ПРИВЕТ ЩТХ МОСКВА");
    let t: Vec<(&str, &str)> = r.tokens.iter().map(|t| (t.text.as_str(), t.kind.as_str())).collect();
    assert_eq!(t, [("ЩРЗ?", "q-question"), ("ЩТХ", "q-code")]);
    assert!(r.tokens[1].meaning.contains("location") && r.tokens[1].meaning.contains("QTH"), "{:?}", r.tokens[1]);
}

#[test]
fn stream_reports_codes_on_final_words() {
    let pcm = latin("CQ DE DL1ABC QRZ? K", None);
    let mut d = StreamDecoder::new(pcm.sr, StreamConfig { decoder: ham(), ..Default::default() });
    let mut evs = vec![];
    for c in pcm.samples.chunks(160) {
        d.push(c);
        evs.extend(d.poll());
    }
    evs.extend(d.flush());
    assert_eq!(d.final_text().trim(), "CQ DE DL1ABC QRZ? K");
    let codes: Vec<(String, String)> = evs
        .iter()
        .filter_map(|e| match e {
            StreamEvent::Code { token } => Some((token.text.clone(), token.kind.clone())),
            _ => None,
        })
        .collect();
    let want: Vec<(String, String)> = [("CQ", "procedure"), ("DE", "procedure"), ("DL1ABC", "callsign"), ("QRZ?", "q-question"), ("K", "procedure")]
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect();
    assert_eq!(codes, want);
    // a code event follows the final segments of its word
    let j = serde_json::to_string(evs.iter().find(|e| matches!(e, StreamEvent::Code { .. })).unwrap()).unwrap();
    assert!(j.starts_with(r#"{"kind":"code","token":{"text":"CQ""#), "{j}");
}
