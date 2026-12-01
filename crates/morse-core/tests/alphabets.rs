use morse_core::{american_timeline, encode_with, hangul, wabun_compose, CodeTable, Codebook, Element, TableKind, TimingParams, TABLES, WABUN_SHIFT_IN, WABUN_SHIFT_OUT};

fn codes(els: &[Element]) -> Vec<String> {
    let mut out = vec![String::new()];
    for e in els {
        match e {
            Element::Dit => out.last_mut().unwrap().push('.'),
            Element::Dah => out.last_mut().unwrap().push('-'),
            Element::Gap1 => {}
            Element::Gap3 => out.push(String::new()),
            Element::Gap7 => {
                out.push(" ".into());
                out.push(String::new());
            }
        }
    }
    out.into_iter().filter(|s| !s.is_empty()).collect()
}

fn decode(t: &CodeTable, els: &[Element]) -> String {
    codes(els).iter().map(|c| if c == " " { " ".to_string() } else { t.decode(c).unwrap_or("*".into()) }).collect()
}

#[test]
fn every_table_builds_without_duplicate_codes_and_round_trips() {
    for d in TABLES {
        let t = CodeTable::from_def(d);
        let mut seen = std::collections::HashSet::new();
        for (c, _) in t.entries() {
            assert!(seen.insert(c.clone()), "{}: duplicate {c}", d.id);
        }
        if matches!(d.kind, TableKind::American | TableKind::Codebook) {
            continue;
        }
        for (code, text) in t.entries() {
            // each single-character entry encodes to its code and back
            if text.chars().count() != 1 {
                assert_eq!(t.decode(code).as_deref(), Some(text.as_str()));
                continue;
            }
            let els = encode_with(text, &t, None, false).unwrap_or_else(|e| panic!("{} {text}: {e}", d.id));
            assert_eq!(codes(&els), vec![code.clone()], "{} {text}", d.id);
            assert_eq!(decode(&t, &els), *text, "{}", d.id);
        }
    }
}

#[test]
fn national_text_round_trips() {
    let cases = [
        ("cyrillic-ru", "СЪЕШЬ ЖЕ ЕЩЁ ЭТИХ МЯГКИХ ФРАНЦУЗСКИХ БУЛОК", "СЪЕШЬ ЖЕ ЕЩЕ ЭТИХ МЯГКИХ ФРАНЦУЗСКИХ БУЛОК"),
        ("cyrillic-uk", "Чуєш їх, доцю, га? Кумедна ж ти, прощайся без ґольфів!", "ЧУЄШ ЇХ, ДОЦЮ, ГА? КУМЕДНА Ж ТИ, ПРОЩАЙСЯ БЕЗ ГОЛЬФІВ!"),
        ("cyrillic-bg", "Ах, чудна българска земьо", "АХ, ЧУДНА БЪЛГАРСКА ЗЕМЬО"),
        ("greek", "Ξεσκεπάζω την ψυχοφθόρα βδελυγμία", "ΞΕΣΚΕΠΑΖΩ ΤΗΝ ΨΥΧΟΦΘΟΡΑ ΒΔΕΛΥΓΜΙΑ"),
        ("hebrew", "שלום עולם", "שלומ עולמ"),
        ("arabic", "مرحبا بالعالم", "مرحبا بالعالم"),
        ("persian", "سلام دنیا", "سلام دنیا"),
        ("latin-de", "Größe über Äpfel", "GRÖßE ÜBER ÄPFEL"),
        ("latin-pl", "Zażółć gęślą jaźń", "ZAŻÓŁĆ GĘŚLĄ JAŹŃ"),
        ("latin-es", "El niño", "EL NIÑO"),
        ("latin-no", "Blåbærsyltetøy", "BLÅBÆRSYLTETØY"),
        ("wabun", "<DO> ガッコウ ヘ イキマス <SN>", "<DO> カ゛ツコウ ヘ イキマス <SN>"),
    ];
    for (id, text, want) in cases {
        let t = CodeTable::builtin(id).unwrap();
        let els = encode_with(text, &t, None, false).unwrap_or_else(|e| panic!("{id}: {e}"));
        assert_eq!(decode(&t, &els), want, "{id}");
    }
}

#[test]
fn wabun_shifts_and_dakuten() {
    let t = CodeTable::builtin("wabun").unwrap();
    let els = encode_with("<DO> パン <SN>", &t, None, false).unwrap();
    let c = codes(&els);
    assert_eq!(c.first().map(String::as_str), Some(WABUN_SHIFT_IN));
    assert_eq!(c.last().map(String::as_str), Some(WABUN_SHIFT_OUT));
    // no kana uses a shift code
    assert!(t.get(WABUN_SHIFT_IN).is_none() && t.get(WABUN_SHIFT_OUT).is_none());
    assert_eq!(wabun_compose("ハ゜ンカ゛ウ゛"), "パンガヴ");
    assert_eq!(t.normalize("がっこう"), "カ゛ツコウ");
}

#[test]
fn skats_composition() {
    let t = CodeTable::builtin("skats").unwrap();
    for word in ["한국", "대한민국", "사랑해요", "꽃", "읽다", "괜찮아", "뭐"] {
        let jamo = t.normalize(word);
        assert!(jamo.chars().all(|c| t.code_of(&c.to_string()).is_some()), "{word}: {jamo}");
        let els = encode_with(word, &t, None, false).unwrap();
        let back = decode(&t, &els);
        assert_eq!(back, jamo);
        // without frequencies the fewest syllables win; these are unambiguous
        if !["꽃", "괜찮아"].contains(&word) {
            assert_eq!(hangul::compose(&back, None), word);
        }
    }
    // ambiguous reading: frequencies decide
    let jamo = hangul::decompose("아까");
    let other: std::collections::HashMap<char, f32> = [('아', -9.0), ('까', -9.0), ('악', -3.0), ('가', -4.0)].into_iter().collect();
    assert_eq!(hangul::compose(&jamo, Some(&other)), "악가");
    let freq: std::collections::HashMap<char, f32> = [('아', -3.0), ('까', -5.0), ('악', -9.0), ('가', -4.0)].into_iter().collect();
    assert_eq!(hangul::compose(&jamo, Some(&freq)), "아까");
}

#[test]
fn chinese_codebook() {
    let cb = Codebook::new([(22, '中'), (948, '国'), (2585, '人')]);
    assert_eq!(cb.to_digits("中国人"), "0022 0948 2585");
    assert_eq!(cb.compose("0022 0948 2585"), "中国人");
    assert_eq!(cb.compose("0022 9999 0948"), "中 9999 国");
    let t = CodeTable::builtin("ctc").unwrap();
    assert_eq!(t.entries().len(), 10);
    let els = encode_with("中国", &t, Some(&cb), false).unwrap();
    assert_eq!(decode(&t, &els), "0022 0948");
}

#[test]
fn american_morse_timing() {
    let p = TimingParams { wpm: 20.0, ..Default::default() };
    let u = 1.2 / 20.0;
    let spans = american_timeline("OL", &p).unwrap();
    // O = dot, internal space (2), dot; letter gap 3; L = long dash 6
    let units: Vec<(bool, f64)> = spans.iter().map(|s| (s.on, (s.dur_s / u * 100.0).round() / 100.0)).collect();
    assert_eq!(units, vec![(true, 1.0), (false, 2.0), (true, 1.0), (false, 3.0), (true, 6.0), (false, 6.0)]);
    let t = CodeTable::builtin("american").unwrap();
    assert_eq!(t.decode(". .").as_deref(), Some("O"));
    assert_eq!(t.decode("0").as_deref(), Some("0"));
}
