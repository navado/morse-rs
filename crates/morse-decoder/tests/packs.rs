//! Language packs: format, limits, multi-alphabet decoding with synthetic
//! models (the real packs are checked by morse-eval's acceptance test).

use morse_core::{encode_with, timeline, CodeTable, TimingParams};
use morse_decoder::{decode_pcm, register_pack, ActivePacks, DecoderConfig, NgramLm, Pack, PackError, Pcm, MAX_PACK_BYTES};
use morse_synth::{render_audio, ChannelParams, ToneParams};

const RU: &str = "МЫ ВЫШЛИ ИЗ ДОМА РАНО УТРОМ И ПОШЛИ ПО ДОРОГЕ К РЕКЕ ГДЕ СТОЯЛА СТАРАЯ МЕЛЬНИЦА \
ВОДА БЫЛА ХОЛОДНОЙ А НЕБО ЯСНЫМ ПТИЦЫ ПЕЛИ В ЛЕСУ И МЫ ДОЛГО СИДЕЛИ НА БЕРЕГУ ГОВОРЯ О ЖИЗНИ \
ПОТОМ МЫ ВЕРНУЛИСЬ ДОМОЙ ГДЕ НАС ЖДАЛ ГОРЯЧИЙ ЧАЙ С ХЛЕБОМ И МЕДОМ БАБУШКА РАССКАЗЫВАЛА НАМ СКАЗКИ";

fn ru_pack() -> Pack {
    let t = CodeTable::builtin("cyrillic-ru").unwrap();
    let text = RU.repeat(20);
    let lm = NgramLm::train(&t, &[(&text, 1.0)], 1.0);
    Pack::new("ru-test", "Russian (test)", "ru", "test", t, Some(lm), vec![], None)
}

fn render(els: &[morse_core::Element], snr: Option<f32>, seed: u64) -> Pcm {
    let spans = timeline(els, &TimingParams { wpm: 20.0, seed, ..Default::default() }).unwrap();
    let ch = ChannelParams { snr_db: snr, seed, ..Default::default() };
    Pcm { sr: 8000, samples: render_audio(&spans, &ToneParams::default(), &ch, 8000, 0.5).unwrap() }
}

#[test]
fn pack_round_trips_and_rejects_bad_input() {
    let p = ru_pack();
    let b = p.to_bytes();
    assert!(b.len() < MAX_PACK_BYTES);
    let q = Pack::from_bytes(&b).unwrap();
    assert_eq!(q, p);
    assert_eq!(Pack::from_bytes(b"XXXX\x01\x00"), Err(PackError::Magic));
    let mut newer = b.clone();
    newer[4] = 99;
    assert_eq!(Pack::from_bytes(&newer), Err(PackError::Version(99)));
    assert_eq!(Pack::from_bytes(&b[..b.len() - 3]), Err(PackError::Corrupt));
    let big = vec![0u8; MAX_PACK_BYTES + 1];
    assert!(matches!(Pack::from_bytes(&big), Err(PackError::TooLarge(_))));
    // the model prefers Russian over shuffled letters
    assert!(p.score_text("МЫ ВЫШЛИ ИЗ ДОМА").unwrap() > p.score_text("ЫМ ЫШВЛИ ЗИ АМОД").unwrap() + 1.0);
}

#[test]
fn default_config_has_no_packs_and_serialises_them_by_id() {
    let cfg = DecoderConfig::default();
    assert!(cfg.packs.is_empty());
    register_pack(ru_pack());
    let c = DecoderConfig { packs: ActivePacks::from_ids(&["en", "ru-test"]).unwrap(), ..cfg };
    let j = serde_json::to_string(&c).unwrap();
    assert!(j.contains(r#""packs":["en","ru-test"]"#), "{j}");
    let back: DecoderConfig = serde_json::from_str(&j).unwrap();
    assert_eq!(back, c);
    assert!(ActivePacks::from_ids(&["nope"]).is_err());
}

#[test]
fn alphabet_identified_per_segment_with_a_latin_call_inside() {
    register_pack(ru_pack());
    let ru = CodeTable::builtin("cyrillic-ru").unwrap();
    let itu = CodeTable::builtin("itu").unwrap();
    let mut els = encode_with("МЫ ДОЛГО СИДЕЛИ НА БЕРЕГУ", &ru, None, false).unwrap();
    els.push(morse_core::Element::Gap7);
    els.extend(encode_with("CQ DE UA3ABC", &itu, None, false).unwrap());
    els.push(morse_core::Element::Gap7);
    els.extend(encode_with("ГОВОРЯ О ЖИЗНИ", &ru, None, false).unwrap());
    let cfg = DecoderConfig { packs: ActivePacks::from_ids(&["en", "ru-test"]).unwrap(), ..Default::default() };
    for snr in [None, Some(12.0)] {
        let r = decode_pcm(&render(&els, snr, 3), &cfg);
        assert_eq!(r.text, "МЫ ДОЛГО СИДЕЛИ НА БЕРЕГУ CQ DE UA3ABC ГОВОРЯ О ЖИЗНИ", "{snr:?}");
        let seq: Vec<&str> = r.segments.iter().map(|s| s.alphabet.as_str()).collect();
        assert_eq!(seq, ["ru-test", "en", "ru-test"]);
        assert!(r.segments[0].end_s < r.segments[1].start_s);
    }
    // a short segment alone: two Russian words still read as Russian
    let r = decode_pcm(&render(&encode_with("ГОРЯЧИЙ ЧАЙ", &ru, None, false).unwrap(), None, 4), &cfg);
    assert_eq!(r.text, "ГОРЯЧИЙ ЧАЙ");
    assert_eq!(r.segments[0].alphabet, "ru-test");
}

#[test]
fn wabun_shift_prosigns_force_the_alphabet() {
    let t = CodeTable::builtin("wabun").unwrap();
    let text = "ワタクシ ハ ケフ ヤマ ヘ イキマス アシタ ハ ウミ ヘ イキマス ".repeat(30);
    let lm = NgramLm::train(&t, &[(&text, 1.0)], 1.0);
    register_pack(Pack::new("ja-test", "Wabun (test)", "ja", "test", t.clone(), Some(lm), vec![], None));
    let itu = CodeTable::builtin("itu").unwrap();
    let mut els = encode_with("CQ DE JA1ABC", &itu, None, false).unwrap();
    els.push(morse_core::Element::Gap7);
    els.extend(encode_with("<DO> ワタクシ ハ ヤマ ヘ イキマス <SN>", &t, None, false).unwrap());
    els.push(morse_core::Element::Gap7);
    els.extend(encode_with("K", &itu, None, false).unwrap());
    let cfg = DecoderConfig { packs: ActivePacks::from_ids(&["en", "ja-test"]).unwrap(), ..Default::default() };
    let r = decode_pcm(&render(&els, None, 5), &cfg);
    assert_eq!(r.text, "CQ DE JA1ABC <DO> ワタクシ ハ ヤマ ヘ イキマス <SN> K");
    let seq: Vec<&str> = r.segments.iter().map(|s| s.alphabet.as_str()).collect();
    assert_eq!(seq, ["en", "ja-test", "en"]);
    // without the Wabun pack the shift is just a prosign
    let r = decode_pcm(&render(&els, None, 5), &DecoderConfig::default());
    assert!(r.text.starts_with("CQ DE JA1ABC <DO> "), "{}", r.text);
}

#[test]
fn untrusted_counts_are_bounded_by_the_input() {
    // 37-byte pack whose codebook claims 2^32-1 entries (review repro)
    let mut b = b"MPK1\x01\x00".to_vec();
    for s in ["x", "x", "x", ""] {
        b.extend_from_slice(&(s.len() as u16).to_le_bytes());
        b.extend_from_slice(s.as_bytes());
    }
    b.push(0); // table kind
    b.extend_from_slice(b"\x05\x00itu-x\x01\x00\x02\x00.-\x01\x00A");
    b.push(0); // no lm
    b.extend_from_slice(&0u32.to_le_bytes());
    b.extend_from_slice(&u32::MAX.to_le_bytes());
    assert!(Pack::from_bytes(&b).is_err());
    // every truncation of a real pack is rejected without a panic
    let full = ru_pack().to_bytes();
    for n in (0..full.len()).step_by(97) {
        assert!(Pack::from_bytes(&full[..n]).is_err());
    }
}

#[test]
fn registering_the_same_pack_again_reuses_its_slot() {
    // an id of its own: the other tests register `ru-test` in parallel
    let mine = || {
        let mut p = ru_pack();
        p.id = "ru-dedupe-test".into();
        p
    };
    let a = register_pack(mine());
    for _ in 0..50 {
        assert_eq!(morse_decoder::try_register_pack(mine()), Ok(a));
    }
    let mut other = mine();
    other.notes = "other build".into();
    let b = register_pack(other);
    assert_ne!(a, b);
    assert_eq!(morse_decoder::find_pack("ru-dedupe-test"), Some(b));
    // switching back makes the first one current again, without a new slot
    assert_eq!(register_pack(mine()), a);
    assert_eq!(morse_decoder::find_pack("ru-dedupe-test"), Some(a));
    assert_eq!(morse_decoder::registered_packs().iter().filter(|p| p.id == "ru-dedupe-test").count(), 1);
}
