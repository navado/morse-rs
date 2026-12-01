//! M7 acceptance: every language pack decodes its held-out texts
//! (`datasets/m7-heldout.json`, from the held-out 10 % of each corpus) with
//! CER under 1 % at clean and 12 dB (target < 1 % at >= 12 dB), with the
//! alphabet locked and with automatic identification against ITU Latin;
//! mixed traffic gets its alphabet sequence right; American Morse decodes.

use std::path::Path;

use morse_decoder::{decode_american, decode_pcm, find_pack, pack, ActivePacks, DecoderConfig, Pack, MAX_PACK_BYTES};
use morse_eval::{cer, load_packs, LangCase};

fn root() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

fn setup() -> (Vec<&'static Pack>, serde_json::Value) {
    let ids = load_packs(&root().join("packs"));
    let packs = std::iter::once(pack(0)).chain(ids.iter().map(|i| pack(find_pack(i).unwrap()))).collect();
    let d: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(root().join("datasets/m7-heldout.json")).unwrap()).unwrap();
    (packs, d)
}

fn decode(c: &LangCase, packs: &[&Pack], ids: &[&str]) -> (f64, Vec<String>) {
    let cfg = DecoderConfig { packs: ActivePacks::from_ids(ids).unwrap(), ..Default::default() };
    let r = decode_pcm(&c.render(packs), &cfg);
    let mut seq: Vec<String> = vec![];
    for s in &r.segments {
        if seq.last() != Some(&s.alphabet) {
            seq.push(s.alphabet.clone());
        }
    }
    (cer(&c.reference(packs), &r.text), seq)
}

#[test]
fn packs_load_within_the_size_limit() {
    let dir = root().join("packs");
    let mut n = 0;
    for e in std::fs::read_dir(&dir).unwrap() {
        let p = e.unwrap().path();
        if p.extension().is_some_and(|x| x == "mpk") {
            let b = std::fs::read(&p).unwrap();
            assert!(b.len() <= MAX_PACK_BYTES, "{}: {} bytes", p.display(), b.len());
            let pk = Pack::from_bytes(&b).unwrap();
            assert_eq!(Some(pk.id.as_str()), p.file_stem().and_then(|s| s.to_str()));
            n += 1;
        }
    }
    assert!(n >= 13, "{n} packs");
}

#[test]
fn every_language_under_one_percent_at_12_db() {
    let (packs, d) = setup();
    let texts = d["texts"].as_object().unwrap();
    let mut report = vec![];
    for (lang, list) in texts {
        let mut sum = [0.0f64; 2];
        let mut n = 0usize;
        for (i, t) in list.as_array().unwrap().iter().enumerate().take(8) {
            for snr_db in [None, Some(12.0)] {
                let c = LangCase {
                    lang: lang.clone(),
                    snr_db,
                    jitter: if i % 2 == 0 { 0.0 } else { 0.1 },
                    wpm: [15.0, 20.0, 30.0][i % 3],
                    parts: vec![(lang.clone(), t.as_str().unwrap().to_string())],
                    seed: 1000 + i as u64,
                    american: false,
                };
                let (locked, _) = decode(&c, &packs, &[lang]);
                let (auto, _) = decode(&c, &packs, &["en", lang]);
                sum[0] += locked;
                sum[1] += auto;
                n += 1;
            }
        }
        let (l, a) = (100.0 * sum[0] / n as f64, 100.0 * sum[1] / n as f64);
        report.push(format!("{lang}: locked {l:.2} % auto {a:.2} %"));
        assert!(l < 1.0 && a < 1.0, "{lang}: locked {l:.2} %, auto {a:.2} %");
    }
    eprintln!("{}", report.join("\n"));
}

#[test]
fn mixed_traffic_alphabet_sequence() {
    let (packs, d) = setup();
    let t = |l: &str, i: usize| d["texts"][l][i].as_str().unwrap().split_whitespace().take(5).collect::<Vec<_>>().join(" ");
    let mut ok = 0;
    let mut total = 0;
    let mut err = 0.0;
    for i in 0..6 {
        let snr_db = if i % 2 == 0 { None } else { Some(12.0) };
        let ru = LangCase {
            lang: "mix-ru".into(),
            snr_db,
            jitter: 0.0,
            wpm: 20.0,
            parts: vec![("ru".into(), t("ru", i)), ("en".into(), "DE UA3ABC".into()), ("ru".into(), t("ru", i + 6))],
            seed: 77 + i as u64,
            american: false,
        };
        let ja = LangCase {
            lang: "mix-ja".into(),
            snr_db,
            jitter: 0.0,
            wpm: 20.0,
            parts: vec![("en".into(), "CQ DE JA1QRT".into()), ("ja".into(), format!("<DO> {} <SN>", t("ja", i))), ("en".into(), "K".into())],
            seed: 99 + i as u64,
            american: false,
        };
        for (c, other) in [(ru, "ru"), (ja, "ja")] {
            let want: Vec<String> = c.parts.iter().map(|p| p.0.clone()).collect();
            let (e, seq) = decode(&c, &packs, &["en", other]);
            ok += (seq == want) as usize;
            total += 1;
            err += e;
        }
    }
    let cer = 100.0 * err / total as f64;
    eprintln!("mixed: {ok}/{total} alphabet sequences right, CER {cer:.2} %");
    assert!(ok * 10 >= total * 9, "{ok}/{total}");
    assert!(cer < 2.0, "{cer:.2} %");
}

#[test]
fn american_morse_decodes() {
    let (packs, _) = setup();
    let texts = ["GRANDMOTHER KEPT HER VIOLIN IN A WOODEN BOX", "EVERY SPRING THE RIVER FLOODS THE LOWER MEADOW", "THE MUSEUM BOUGHT A RARE MAP OF THE ISLAND"];
    let mut err = 0.0;
    for (i, t) in texts.iter().enumerate() {
        for snr_db in [None, Some(12.0)] {
            let c = LangCase { lang: "american".into(), snr_db, jitter: 0.0, wpm: 20.0, parts: vec![("en".into(), t.to_string())], seed: 5 + i as u64, american: true };
            let r = decode_american(&c.render(&packs), &DecoderConfig::default());
            err += cer(t, &r.text);
        }
    }
    let cer = 100.0 * err / 6.0;
    assert!(cer < 2.0, "American CER {cer:.2} %");
}
