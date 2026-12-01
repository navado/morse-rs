//! Code tables other than ITU Latin, as data: `(code, text)` pairs.
//!
//! Sources (checked entry by entry; disagreements noted where they exist):
//! - Latin extensions, Cyrillic, Greek, Hebrew, Arabic, Persian:
//!   Wikipedia, "Morse code for non-Latin alphabets" and "Morse code"
//!   (section "Letters, numbers, punctuation, prosigns ... non-Latin
//!   extensions"), wikitext retrieved 2026-12-01, cross-checked with the
//!   national Wikipedias (ru "Азбука Морзе", uk "Абетка Морзе", bg
//!   "Морзова азбука", el "Κώδικας Μορς", he "קוד מורס", ar "ترميز مورس",
//!   fa "کد مورس", de "Morsecode", es "Código morse"); ITU letters, digits
//!   and punctuation from ITU-R M.1677-1 (10/2009).
//!   Russian domestic punctuation (`......` for the full stop, `.-.-.-`
//!   for the comma) is not used: the tables keep the ITU signs.
//! - Wabun: Wikipedia "Wabun code" and ja.wikipedia "モールス符号" (和文).
//! - SKATS / Korean: Wikipedia "SKATS" and ko.wikipedia "모스 부호".
//! - American Morse: see `american.rs`.
//!
//! Digits and ITU punctuation are added to every table except where a code
//! is taken by a letter of that table (`CodeTable::from_def`).

/// German: Wikipedia "Morse code" (non-Latin extensions), de.wikipedia "Morsecode".
pub const LATIN_DE: &[(&str, &str)] = &[(".-.-", "Ä"), ("---.", "Ö"), ("..--", "Ü"), ("...--..", "ß"), ("----", "CH")];

/// Polish: pl.wikipedia "Kod Morse'a" and Wikipedia "Morse code".
pub const LATIN_PL: &[(&str, &str)] = &[
    (".-.-", "Ą"),
    ("-.-..", "Ć"),
    ("..-..", "Ę"),
    (".-..-", "Ł"),
    ("--.--", "Ń"),
    ("---.", "Ó"),
    ("...-...", "Ś"),
    ("--..-.", "Ź"),
    ("--..-", "Ż"),
    ("----", "CH"),
];

/// Spanish: Ñ (Wikipedia "Morse code"), CH; accented vowels are sent plain.
pub const LATIN_ES: &[(&str, &str)] = &[("--.--", "Ñ"), ("----", "CH")];

/// Swedish / Finnish: Å Ä Ö (sv.wikipedia "Morsealfabetet").
pub const LATIN_SV: &[(&str, &str)] = &[(".--.-", "Å"), (".-.-", "Ä"), ("---.", "Ö")];

/// Norwegian / Danish: Æ Ø Å (no.wikipedia "Morsealfabetet").
pub const LATIN_NO: &[(&str, &str)] = &[(".-.-", "Æ"), ("---.", "Ø"), (".--.-", "Å")];

/// Russian (33 letters; Ё is sent as Е). Wikipedia "Russian Morse code".
pub const CYRILLIC_RU: &[(&str, &str)] = &[
    (".-", "А"),
    ("-...", "Б"),
    (".--", "В"),
    ("--.", "Г"),
    ("-..", "Д"),
    (".", "Е"),
    ("...-", "Ж"),
    ("--..", "З"),
    ("..", "И"),
    (".---", "Й"),
    ("-.-", "К"),
    (".-..", "Л"),
    ("--", "М"),
    ("-.", "Н"),
    ("---", "О"),
    (".--.", "П"),
    (".-.", "Р"),
    ("...", "С"),
    ("-", "Т"),
    ("..-", "У"),
    ("..-.", "Ф"),
    ("....", "Х"),
    ("-.-.", "Ц"),
    ("---.", "Ч"),
    ("----", "Ш"),
    ("--.-", "Щ"),
    ("--.--", "Ъ"),
    ("-.--", "Ы"),
    ("-..-", "Ь"),
    ("..-..", "Э"),
    ("..--", "Ю"),
    (".-.-", "Я"),
];

/// Ukrainian: uk.wikipedia "Абетка Морзе" (Regulation variant) and
/// Wikipedia "Morse code for non-Latin alphabets". И takes the code of
/// Russian Ы, І that of И, Є that of Э; Ї .---. as in EN-NL (the Plast
/// variant; the Regulation sends it as І). Ґ is sent as Г.
pub const CYRILLIC_UK: &[(&str, &str)] = &[
    (".-", "А"),
    ("-...", "Б"),
    (".--", "В"),
    ("--.", "Г"),
    ("-..", "Д"),
    (".", "Е"),
    ("..-..", "Є"),
    ("...-", "Ж"),
    ("--..", "З"),
    ("-.--", "И"),
    ("..", "І"),
    (".---.", "Ї"),
    (".---", "Й"),
    ("-.-", "К"),
    (".-..", "Л"),
    ("--", "М"),
    ("-.", "Н"),
    ("---", "О"),
    (".--.", "П"),
    (".-.", "Р"),
    ("...", "С"),
    ("-", "Т"),
    ("..-", "У"),
    ("..-.", "Ф"),
    ("....", "Х"),
    ("-.-.", "Ц"),
    ("---.", "Ч"),
    ("----", "Ш"),
    ("--.-", "Щ"),
    ("-..-", "Ь"),
    ("..--", "Ю"),
    (".-.-", "Я"),
];

/// Bulgarian: bg.wikipedia "Морзова азбука". Ъ takes the code of X
/// (Russian Ь), Ь that of Y (Russian Ы).
pub const CYRILLIC_BG: &[(&str, &str)] = &[
    (".-", "А"),
    ("-...", "Б"),
    (".--", "В"),
    ("--.", "Г"),
    ("-..", "Д"),
    (".", "Е"),
    ("...-", "Ж"),
    ("--..", "З"),
    ("..", "И"),
    (".---", "Й"),
    ("-.-", "К"),
    (".-..", "Л"),
    ("--", "М"),
    ("-.", "Н"),
    ("---", "О"),
    (".--.", "П"),
    (".-.", "Р"),
    ("...", "С"),
    ("-", "Т"),
    ("..-", "У"),
    ("..-.", "Ф"),
    ("....", "Х"),
    ("-.-.", "Ц"),
    ("---.", "Ч"),
    ("----", "Ш"),
    ("--.-", "Щ"),
    ("-..-", "Ъ"),
    ("-.--", "Ь"),
    ("..--", "Ю"),
    (".-.-", "Я"),
];

/// Greek: Wikipedia "Morse code for non-Latin alphabets" (Greek). The
/// diphthong codes are read but never produced by the encoder.
pub const GREEK: &[(&str, &str)] = &[
    (".-", "Α"),
    ("-...", "Β"),
    ("--.", "Γ"),
    ("-..", "Δ"),
    (".", "Ε"),
    ("--..", "Ζ"),
    ("....", "Η"),
    ("-.-.", "Θ"),
    ("..", "Ι"),
    ("-.-", "Κ"),
    (".-..", "Λ"),
    ("--", "Μ"),
    ("-.", "Ν"),
    ("-..-", "Ξ"),
    ("---", "Ο"),
    (".--.", "Π"),
    (".-.", "Ρ"),
    ("...", "Σ"),
    ("-", "Τ"),
    ("-.--", "Υ"),
    ("..-.", "Φ"),
    ("----", "Χ"),
    ("--.-", "Ψ"),
    (".--", "Ω"),
    // obsolete diphthongs (EN-NL, el.wikipedia); ΕΙ (= Σ) and ΟΙ (= 8) left out
    (".-.-", "ΑΙ"),
    ("..--", "ΑΥ"),
    ("---.", "ΕΥ"),
    ("...-", "ΗΥ"),
    ("..-", "ΟΥ"),
    (".---", "ΥΙ"),
];

/// Hebrew: Wikipedia "Morse code for non-Latin alphabets" (Hebrew); final
/// forms share the code of the base letter.
pub const HEBREW: &[(&str, &str)] = &[
    (".-", "א"),
    ("-...", "ב"),
    ("--.", "ג"),
    ("-..", "ד"),
    ("---", "ה"),
    (".", "ו"),
    ("--..", "ז"),
    ("....", "ח"),
    ("..-", "ט"),
    ("..", "י"),
    ("-.-", "כ"),
    (".-..", "ל"),
    ("--", "מ"),
    ("-.", "נ"),
    ("-.-.", "ס"),
    (".---", "ע"),
    (".--.", "פ"),
    (".--", "צ"),
    ("--.-", "ק"),
    (".-.", "ר"),
    ("...", "ש"),
    ("-", "ת"),
];

/// Arabic: Wikipedia "Morse code for non-Latin alphabets" (Arabic).
pub const ARABIC: &[(&str, &str)] = &[
    (".-", "ا"),
    ("-...", "ب"),
    ("-", "ت"),
    ("-.-.", "ث"),
    (".---", "ج"),
    ("....", "ح"),
    ("---", "خ"),
    ("-..", "د"),
    ("--..", "ذ"),
    (".-.", "ر"),
    ("---.", "ز"),
    ("...", "س"),
    ("----", "ش"),
    ("-..-", "ص"),
    ("...-", "ض"),
    ("..-", "ط"),
    ("-.--", "ظ"),
    (".-.-", "ع"),
    ("--.", "غ"),
    ("..-.", "ف"),
    ("--.-", "ق"),
    ("-.-", "ك"),
    (".-..", "ل"),
    ("--", "م"),
    ("-.", "ن"),
    ("..-..", "ه"),
    (".--", "و"),
    ("..", "ي"),
    (".", "ء"),
];

/// Persian: Wikipedia "Morse code for non-Latin alphabets" (Persian).
pub const PERSIAN: &[(&str, &str)] = &[
    (".-", "ا"),
    ("-...", "ب"),
    (".--.", "پ"),
    ("-", "ت"),
    ("-.-.", "ث"),
    (".---", "ج"),
    ("---.", "چ"),
    ("....", "ح"),
    ("-..-", "خ"),
    ("-..", "د"),
    ("...-", "ذ"),
    (".-.", "ر"),
    ("--..", "ز"),
    ("--.", "ژ"),
    ("...", "س"),
    ("----", "ش"),
    (".-.-", "ص"),
    ("..-..", "ض"),
    ("..-", "ط"),
    ("-.--", "ظ"),
    ("---", "ع"),
    ("..--", "غ"),
    ("..-.", "ف"),
    ("...---", "ق"),
    ("-.-", "ک"),
    ("--.-", "گ"),
    (".-..", "ل"),
    ("--", "م"),
    ("-.", "ن"),
    (".--", "و"),
    (".", "ه"),
    ("..", "ی"),
];

/// Wabun (Japanese kana): Wikipedia "Wabun code", ja.wikipedia "モールス符号".
/// Dakuten and handakuten are separate codes after the kana they modify.
pub const WABUN: &[(&str, &str)] = &[
    ("--.--", "ア"),
    (".-", "イ"),
    ("..-", "ウ"),
    ("-.---", "エ"),
    (".-...", "オ"),
    (".-..", "カ"),
    ("-.-..", "キ"),
    ("...-", "ク"),
    ("-.--", "ケ"),
    ("----", "コ"),
    ("-.-.-", "サ"),
    ("--.-.", "シ"),
    ("---.-", "ス"),
    (".---.", "セ"),
    ("---.", "ソ"),
    ("-.", "タ"),
    ("..-.", "チ"),
    (".--.", "ツ"),
    (".-.--", "テ"),
    ("..-..", "ト"),
    (".-.", "ナ"),
    ("-.-.", "ニ"),
    ("....", "ヌ"),
    ("--.-", "ネ"),
    ("..--", "ノ"),
    ("-...", "ハ"),
    ("--..-", "ヒ"),
    ("--..", "フ"),
    (".", "ヘ"),
    ("-..", "ホ"),
    ("-..-", "マ"),
    ("..-.-", "ミ"),
    ("-", "ム"),
    ("-...-", "メ"),
    ("-..-.", "モ"),
    (".--", "ヤ"),
    ("-..--", "ユ"),
    ("--", "ヨ"),
    ("...", "ラ"),
    ("--.", "リ"),
    ("-.--.", "ル"),
    ("---", "レ"),
    (".-.-", "ロ"),
    ("-.-", "ワ"),
    (".-..-", "ヰ"),
    (".--..", "ヱ"),
    (".---", "ヲ"),
    (".-.-.", "ン"),
    ("..", "゛"),
    ("..--.", "゜"),
    (".--.-", "ー"),
    (".-.-.-", "、"),
    // .-.-.. is 」 (paragraph) in ja.wikipedia (無線局運用規則); en.wikipedia says 。
    (".-.-..", "」"),
    ("-.--.-", "（"),
    (".-..-.", "）"),
];

/// SKATS (Standard Korean Alphabet Transliteration System): each jamo is
/// sent with the ITU code of its Latin letter. Wikipedia "SKATS".
/// Double consonants and compound vowels are sent as two jamo.
pub const SKATS: &[(&str, &str)] = &[
    (".-..", "ㄱ"),  // L
    ("..-.", "ㄴ"),  // F
    ("-...", "ㄷ"),  // B
    ("...-", "ㄹ"),  // V
    ("--", "ㅁ"),    // M
    (".--", "ㅂ"),   // W
    ("--.", "ㅅ"),   // G
    ("-.-", "ㅇ"),   // K
    (".--.", "ㅈ"),  // P
    ("-.-.", "ㅊ"),  // C
    ("-..-", "ㅋ"),  // X
    ("--..", "ㅌ"),  // Z
    ("---", "ㅍ"),   // O
    (".---", "ㅎ"),  // J
    (".", "ㅏ"),     // E
    ("..", "ㅑ"),    // I
    ("-", "ㅓ"),     // T
    ("...", "ㅕ"),   // S
    (".-", "ㅗ"),    // A
    ("-.", "ㅛ"),    // N
    ("....", "ㅜ"),  // H
    (".-.", "ㅠ"),   // R
    ("-..", "ㅡ"),   // D
    ("..-", "ㅣ"),   // U
    ("--.-", "ㅐ"),  // Q
    ("-.--", "ㅔ"),  // Y
];

/// Wabun shift into kana: DO (`-..---`).
pub const WABUN_SHIFT_IN: &str = "-..---";
/// Shift back to Latin: SN / VE (`...-.`).
pub const WABUN_SHIFT_OUT: &str = "...-.";
