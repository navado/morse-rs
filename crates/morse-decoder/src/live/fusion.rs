//! Audio/video fusion on words.
//!
//! The light's words are moved onto the audio clock by the lag found by
//! cross-correlating the two keying envelopes (`align_envelopes`). Then the
//! words of both sources are grouped into clusters of overlapping time
//! spans. A cluster with words from one source only (the other was silent,
//! dropped out or lost the light) takes them as they are; a cluster with
//! words from both takes, in this order: the source without a dropout
//! inside the cluster (input missing there: a cut word), the one that
//! decoded more characters (decoded minus unknown `*`), the better timing
//! fit (lower misfit), audio. Evidence is not combined below the word
//! level: the two decoders' lattices are separate, and picking per segment
//! keeps every word explainable by one stream.

use super::track::Word;
use super::Source;

/// Words closer than this (seconds) belong to one cluster.
const MARGIN_S: f64 = 0.02;

/// Fuse audio words `a` with video words `v` (already on the audio clock).
pub fn fuse(a: &[Word], v: &[Word]) -> Vec<Word> {
    let mut all: Vec<&Word> = a.iter().chain(v).collect();
    all.sort_by(|x, y| x.start_s.total_cmp(&y.start_s));
    let mut out = Vec::new();
    let mut i = 0;
    while i < all.len() {
        let mut end = all[i].end_s;
        let mut j = i + 1;
        while j < all.len() && all[j].start_s <= end + MARGIN_S {
            end = end.max(all[j].end_s);
            j += 1;
        }
        let cl = &all[i..j];
        let score = |s: Source| {
            let ws: Vec<&&Word> = cl.iter().filter(|w| w.source == s).collect();
            let chars: i64 = ws.iter().map(|w| w.valid_chars() as i64 - w.unknown_chars() as i64).sum();
            let misfit = ws.iter().map(|w| w.misfit).fold(0.0f32, f32::max);
            let damaged = ws.iter().any(|w| w.damaged);
            (ws.len(), (!damaged, chars, -misfit))
        };
        let (na, ka) = score(Source::Audio);
        let (nv, kv) = score(Source::Video);
        let better = |a: (bool, i64, f32), v: (bool, i64, f32)| (a.0, a.1).cmp(&(v.0, v.1)).then(a.2.total_cmp(&v.2));
        let pick = if na == 0 {
            Source::Video
        } else if nv == 0 || better(ka, kv) != std::cmp::Ordering::Less {
            Source::Audio
        } else {
            Source::Video
        };
        out.extend(cl.iter().filter(|w| w.source == pick).map(|w| (*w).clone()));
        i = j;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(text: &str, a: f64, b: f64, source: Source, misfit: f32) -> Word {
        Word { text: text.into(), start_s: a, end_s: b, source, misfit, damaged: false }
    }

    #[test]
    fn fills_gaps_and_picks_the_better_word() {
        let a = [w("CQ", 0.0, 1.0, Source::Audio, 0.05), w("D*", 2.0, 2.6, Source::Audio, 0.05), w("K", 6.0, 6.3, Source::Audio, 0.05)];
        let v = [w("CQ", 0.02, 1.01, Source::Video, 0.08), w("DE", 2.01, 3.0, Source::Video, 0.08), w("W1AW", 4.0, 5.5, Source::Video, 0.08)];
        let f: Vec<(String, Source)> = fuse(&a, &v).into_iter().map(|w| (w.text, w.source)).collect();
        assert_eq!(f, [("CQ".into(), Source::Audio), ("DE".into(), Source::Video), ("W1AW".into(), Source::Video), ("K".into(), Source::Audio)]);
        // a word cut by a dropout loses even with as many characters
        let mut a2 = [w("CN", 0.0, 1.0, Source::Audio, 0.05)];
        a2[0].damaged = true;
        let f = fuse(&a2, &[w("CQ", 0.0, 1.0, Source::Video, 0.08)]);
        assert_eq!(f[0].text, "CQ");
    }
}
