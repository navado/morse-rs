use morse_core::{encode, itu_code, CoreError, Element, EncodeOpts};
use Element::*;

fn enc(s: &str) -> Result<Vec<Element>, CoreError> {
    encode(s, EncodeOpts::default())
}

#[test]
fn itu_table_basics() {
    assert_eq!(itu_code('A'), Some(".-"));
    assert_eq!(itu_code('0'), Some("-----"));
    assert_eq!(itu_code('?'), Some("..--.."));
    assert_eq!(itu_code('@'), Some(".--.-."));
    assert_eq!(itu_code('é'), None);
}

#[test]
fn encodes_paris() {
    let e = enc("PARIS").unwrap();
    // P .--.  A .-  R .-.  I ..  S ...
    let expect = vec![
        Dit, Gap1, Dah, Gap1, Dah, Gap1, Dit, Gap3, Dit, Gap1, Dah, Gap3, Dit, Gap1, Dah, Gap1,
        Dit, Gap3, Dit, Gap1, Dit, Gap3, Dit, Gap1, Dit, Gap1, Dit,
    ];
    assert_eq!(e, expect);
}

#[test]
fn word_gap_and_space_collapse() {
    let e = enc("A  B").unwrap();
    assert_eq!(e.iter().filter(|x| **x == Gap7).count(), 1);
    assert!(!e.contains(&Gap3));
}

#[test]
fn trailing_space_gives_trailing_word_gap() {
    let e = enc("E ").unwrap();
    assert_eq!(e, vec![Dit, Gap7]);
}

#[test]
fn prosign_is_one_character() {
    // <SK> = ...-.-
    let e = enc("<SK>").unwrap();
    assert_eq!(e, vec![Dit, Gap1, Dit, Gap1, Dit, Gap1, Dah, Gap1, Dit, Gap1, Dah]);
}

#[test]
fn unknown_prosign_is_error() {
    assert!(matches!(enc("<ZZZ>"), Err(CoreError::UnknownProsign(_))));
}

#[test]
fn unsupported_char() {
    assert_eq!(enc("é"), Err(CoreError::UnsupportedChar('é')));
    let e = encode("AéB", EncodeOpts { skip_unsupported: true }).unwrap();
    assert_eq!(e, enc("AB").unwrap());
}

#[test]
fn empty_is_error() {
    assert_eq!(enc(""), Err(CoreError::Empty));
    assert_eq!(enc("   "), Err(CoreError::Empty));
}

#[test]
fn lowercase_equals_uppercase() {
    assert_eq!(enc("cq de k").unwrap(), enc("CQ DE K").unwrap());
}

#[test]
fn reverse_lookup() {
    use morse_core::{decode_code, ITU_CHARS};
    for c in ITU_CHARS.chars() {
        assert_eq!(decode_code(itu_code(c).unwrap()).unwrap(), c.to_string());
    }
    assert_eq!(decode_code("...-.-").unwrap(), "<SK>");
    assert_eq!(decode_code(".-.-.").unwrap(), "+");
    assert_eq!(decode_code("........-"), None);
}
