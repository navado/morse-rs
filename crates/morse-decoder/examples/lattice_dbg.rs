//! Print the fitted duration model and both readings for WAV files.
use morse_decoder::*;
fn main() -> anyhow::Result<()> {
    let cfg = DecoderConfig::default();
    for p in std::env::args().skip(1) {
        let pcm = read_wav(std::path::Path::new(&p))?;
        let Some(c) = find_carrier_with(&pcm, cfg.min_peak_db) else { continue };
        let Some(a) = analyse(&baseband(&pcm, c.freq_hz), &cfg, None, false) else { continue };
        let m = DurationModel::fit(&a.events, &a.est);
        let u = a.est.dit_s;
        println!(
            "== {p}\n  est u {:.1} ms split mark {:.2}u char {:.2}u word {:.2}u misfit {:.3}",
            u * 1e3,
            a.est.mark_split_s / u,
            a.est.char_split_s / u,
            a.est.word_split_s / u,
            a.misfit
        );
        println!("  marks {:?} rel {:.3}", m.marks.map(|c| (format!("{:.2}u", c.mean_s / u), format!("{:.2}", c.weight))), m.rel_mark);
        println!("  spaces {:?} rel {:.3}", m.spaces.map(|c| (format!("{:.2}u", c.mean_s / u), format!("{:.2}", c.weight))), m.rel_space);
        let hard: String = tokens(&a.events, &a.est, true).iter().map(|t| t.text.as_str()).collect();
        let lat: String =
            decode_lattice(&a.events, &a.est, Prior::builtin(), LatticeConfig { lm_weight: cfg.lm_weight, ..Default::default() }, true).iter().map(|t| t.text.as_str()).collect();
        println!("  hard {hard}\n  latt {lat}");
    }
    Ok(())
}
