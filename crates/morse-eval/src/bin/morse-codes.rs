//! Code-pack evaluation (M11): CER and call-sign token accuracy on held-out
//! ham texts and generated contest exchanges, with and without code packs.
//!
//! morse-codes --out out/m11/codes.md [--seed S] [--weights 0,1,2] [--codes ham] [--repeats 3]
//!
//! Tune `--weights` with a seed other than the report seed (`CODES_SEED`).

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::PathBuf;

use anyhow::Result;
use clap::Parser;
use morse_decoder::{decode_pcm, ActiveCodes, DecoderConfig};
use morse_eval::{call_accuracy, cer, code_cases, HeldoutCase, CODES_SEED};

#[derive(Parser)]
struct Args {
    #[arg(long)]
    out: PathBuf,
    #[arg(long, default_value_t = CODES_SEED)]
    seed: u64,
    /// Code weights to compare; 0 = no code packs (the baseline).
    #[arg(long, value_delimiter = ',', default_value = "0,2")]
    weights: Vec<f32>,
    /// Code packs used for every weight above 0.
    #[arg(long, value_delimiter = ',', default_value = "ham")]
    codes: Vec<String>,
    #[arg(long, default_value_t = 3)]
    repeats: usize,
}

fn par_map<T: Sync, R: Send>(xs: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let k = std::thread::available_parallelism().map_or(4, |n| n.get());
    let chunk = xs.len().div_ceil(k).max(1);
    std::thread::scope(|s| {
        let hs: Vec<_> = xs.chunks(chunk).map(|c| s.spawn(|| c.iter().map(&f).collect::<Vec<R>>())).collect();
        hs.into_iter().flat_map(|h| h.join().expect("worker")).collect()
    })
}

#[derive(Default, Clone, Copy)]
struct Cell {
    n: usize,
    cer: f64,
    calls: usize,
    found: usize,
}

fn main() -> Result<()> {
    let a = Args::parse();
    let codes = ActiveCodes::from_ids(&a.codes).map_err(anyhow::Error::msg)?;
    let cases = code_cases(a.seed, a.repeats);
    let pcms: Vec<_> = par_map(&cases, |c: &HeldoutCase| c.render());
    let mut md = format!("# Code packs: CER and call-sign accuracy\n\n{} cases, seed {}, codes `{}`.\n\n", cases.len(), a.seed, a.codes.join(","));
    let mut table: BTreeMap<(String, String), Vec<Cell>> = BTreeMap::new();
    for (wi, &w) in a.weights.iter().enumerate() {
        let cfg = if w > 0.0 { DecoderConfig { codes, code_weight: w, ..Default::default() } } else { DecoderConfig::default() };
        let idx: Vec<usize> = (0..cases.len()).collect();
        let res: Vec<(f64, (usize, usize))> = par_map(&idx, |&i| {
            let got = decode_pcm(&pcms[i], &cfg).text;
            (cer(&cases[i].text, &got), call_accuracy(&cases[i].text, &got))
        });
        for (c, (e, (f, n))) in cases.iter().zip(&res) {
            let band = if c.snr_db.is_some_and(|s| s < 3.0) { "0 dB" } else { ">=3 dB" };
            for key in [(c.kind.to_string(), c.snr_tag()), (c.kind.to_string(), band.to_string()), ("all".to_string(), band.to_string())] {
                let v = table.entry(key).or_insert_with(|| vec![Cell::default(); a.weights.len()]);
                let cell = &mut v[wi];
                cell.n += 1;
                cell.cer += e;
                cell.calls += n;
                cell.found += f;
            }
        }
        let (e, f, n) = res.iter().fold((0.0, 0, 0), |s, (e, (f, n))| (s.0 + e, s.1 + f, s.2 + n));
        println!("weight {w}: CER {:.2} %, calls {}/{} ({:.1} %)", 100.0 * e / res.len() as f64, f, n, 100.0 * f as f64 / n.max(1) as f64);
    }
    let heads: Vec<String> = a.weights.iter().map(|w| if *w > 0.0 { format!("w={w}") } else { "no codes".into() }).collect();
    writeln!(md, "Each cell: CER % / call signs found %.\n\n| kind | SNR | n | {} |\n|---|---|---|{}", heads.join(" | "), "---|".repeat(heads.len()))?;
    let order = |s: &str| match s {
        "clean" => 0,
        "12" => 1,
        "6" => 2,
        "3" => 3,
        "0" => 4,
        ">=3 dB" => 5,
        _ => 6,
    };
    let mut keys: Vec<&(String, String)> = table.keys().collect();
    keys.sort_by_key(|(k, s)| (k == "all", k.clone(), order(s)));
    for k in keys {
        let v = &table[k];
        let cells: Vec<String> = v.iter().map(|c| format!("{:.2} / {:.1}", 100.0 * c.cer / c.n as f64, 100.0 * c.found as f64 / c.calls.max(1) as f64)).collect();
        writeln!(md, "| {} | {} | {} | {} |", k.0, k.1, v[0].n, cells.join(" | "))?;
    }
    std::fs::write(&a.out, md)?;
    Ok(())
}
