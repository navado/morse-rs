use morse_eval::{cer, normalize, wer};

#[test]
fn cer_values() {
    assert_eq!(cer("PARIS", "PARIS"), 0.0);
    assert!((cer("PARIS", "PARS") - 0.2).abs() < 1e-12);
    assert_eq!(cer("AB", ""), 1.0);
    assert!((cer("AB", "ABCD") - 1.0).abs() < 1e-12);
    assert_eq!(cer("", ""), 0.0);
    assert_eq!(cer("", "X"), 1.0);
}

#[test]
fn cer_normalizes() {
    assert_eq!(cer("cq  de k", " CQ DE K "), 0.0);
}

#[test]
fn wer_values() {
    assert!((wer("CQ DE K", "CQ K") - 1.0 / 3.0).abs() < 1e-12);
    assert_eq!(wer("CQ DE K", "CQ DE K"), 0.0);
}

#[test]
fn normalize_rules() {
    assert_eq!(normalize("  cq  de\tk "), "CQ DE K");
}
