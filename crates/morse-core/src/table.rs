//! ITU-R M.1677 Latin table plus common prosigns.

/// ITU code for a character, as a `.`/`-` pattern. Case-insensitive.
pub fn itu_code(c: char) -> Option<&'static str> {
    Some(match c.to_ascii_uppercase() {
        'A' => ".-",
        'B' => "-...",
        'C' => "-.-.",
        'D' => "-..",
        'E' => ".",
        'F' => "..-.",
        'G' => "--.",
        'H' => "....",
        'I' => "..",
        'J' => ".---",
        'K' => "-.-",
        'L' => ".-..",
        'M' => "--",
        'N' => "-.",
        'O' => "---",
        'P' => ".--.",
        'Q' => "--.-",
        'R' => ".-.",
        'S' => "...",
        'T' => "-",
        'U' => "..-",
        'V' => "...-",
        'W' => ".--",
        'X' => "-..-",
        'Y' => "-.--",
        'Z' => "--..",
        '0' => "-----",
        '1' => ".----",
        '2' => "..---",
        '3' => "...--",
        '4' => "....-",
        '5' => ".....",
        '6' => "-....",
        '7' => "--...",
        '8' => "---..",
        '9' => "----.",
        '.' => ".-.-.-",
        ',' => "--..--",
        '?' => "..--..",
        '\'' => ".----.",
        '!' => "-.-.--",
        '/' => "-..-.",
        '(' => "-.--.",
        ')' => "-.--.-",
        '&' => ".-...",
        ':' => "---...",
        ';' => "-.-.-.",
        '=' => "-...-",
        '+' => ".-.-.",
        '-' => "-....-",
        '_' => "..--.-",
        '"' => ".-..-.",
        '$' => "...-..-",
        '@' => ".--.-.",
        _ => return None,
    })
}

/// Prosigns written as `<XX>` in text, sent as one character without letter gaps.
pub fn prosign_code(name: &str) -> Option<&'static str> {
    Some(match name.to_ascii_uppercase().as_str() {
        "AR" => ".-.-.",
        "AS" => ".-...",
        "BK" => "-...-.-",
        "BT" => "-...-",
        "CT" | "KA" => "-.-.-",
        "HH" => "........",
        "KN" => "-.--.",
        "SK" | "VA" => "...-.-",
        "SN" | "VE" => "...-.",
        "SOS" => "...---...",
        "DO" => "-..---",
        _ => return None,
    })
}

/// Every character with an ITU code.
pub const ITU_CHARS: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789.,?'!/()&:;=+-_\"$@";
/// Prosign names accepted in `<..>` syntax.
pub const PROSIGNS: &[&str] = &["AR", "AS", "BK", "BT", "CT", "HH", "KN", "SK", "SN", "SOS", "DO"];

/// Reverse lookup: pattern -> text. Characters win over prosigns that share
/// a code (`.-.-.` is `+`, not `<AR>`); other prosigns come back as `<SK>`.
pub fn decode_code(pattern: &str) -> Option<String> {
    use std::collections::HashMap;
    use std::sync::OnceLock;
    static MAP: OnceLock<HashMap<&'static str, String>> = OnceLock::new();
    let map = MAP.get_or_init(|| {
        let mut m = HashMap::new();
        for p in PROSIGNS {
            m.insert(prosign_code(p).expect("listed prosign"), format!("<{p}>"));
        }
        for c in ITU_CHARS.chars() {
            m.insert(itu_code(c).expect("listed char"), c.to_string());
        }
        m
    });
    map.get(pattern).cloned()
}
