use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

use anyhow::{Context, Result};
use morse_synth::Truth;
use serde::Serialize;

use crate::metrics::{cer, wer};

/// Anything that turns a media file into text.
pub trait Decoder {
    fn name(&self) -> &str;
    fn decode_file(&self, media: &Path) -> Result<String>;
}

/// Reads the answer from the truth file. Validates the harness itself.
pub struct OracleDecoder;

impl Decoder for OracleDecoder {
    fn name(&self) -> &str {
        "oracle"
    }
    fn decode_file(&self, media: &Path) -> Result<String> {
        let truth = media.with_extension("truth.json");
        let t: Truth = serde_json::from_str(&std::fs::read_to_string(&truth).with_context(|| format!("read {}", truth.display()))?)?;
        Ok(t.text)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct CaseResult {
    pub id: String,
    pub tags: Vec<String>,
    pub reference: String,
    pub hypothesis: String,
    pub cer: f64,
    pub wer: f64,
    pub decode_s: f64,
    pub signal_s: f64,
    /// Real-time factor: decode time / signal duration (lower is faster).
    pub rtf: f64,
    pub error: Option<String>,
}

fn truth_files(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .with_context(|| format!("read dataset {}", dir.display()))?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.to_string_lossy().ends_with(".truth.json"))
        .collect();
    v.sort();
    Ok(v)
}

/// Decode every case in `dataset_dir`. Decoder failures are recorded with CER 1.
pub fn run(dataset_dir: &Path, dec: &dyn Decoder) -> Result<Vec<CaseResult>> {
    run_filtered(dataset_dir, dec, &[])
}

/// Like `run`, but only cases whose tags include every entry of `filter`.
pub fn run_filtered(dataset_dir: &Path, dec: &dyn Decoder, filter: &[String]) -> Result<Vec<CaseResult>> {
    let mut out = Vec::new();
    for tf in truth_files(dataset_dir)? {
        let t: Truth = serde_json::from_str(&std::fs::read_to_string(&tf)?).with_context(|| format!("parse {}", tf.display()))?;
        if !filter.iter().all(|f| t.tags.contains(f)) {
            continue;
        }
        let media = dataset_dir.join(t.media.first().context("truth lists no media")?);
        let t0 = Instant::now();
        let res = dec.decode_file(&media);
        let decode_s = t0.elapsed().as_secs_f64();
        let (hyp, error) = match res {
            Ok(h) => (h, None),
            Err(e) => (String::new(), Some(format!("{e:#}"))),
        };
        let (c, w) = if error.is_some() { (1.0, 1.0) } else { (cer(&t.text, &hyp), wer(&t.text, &hyp)) };
        out.push(CaseResult {
            id: t.id,
            tags: t.tags,
            reference: t.text,
            hypothesis: hyp,
            cer: c,
            wer: w,
            decode_s,
            signal_s: t.duration_s,
            rtf: decode_s / t.duration_s.max(1e-9),
            error,
        });
    }
    Ok(out)
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Stats {
    pub count: usize,
    pub mean_cer: f64,
    pub p90_cer: f64,
    pub mean_wer: f64,
    pub mean_rtf: f64,
    pub errors: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct GroupRow {
    pub key: String,
    pub value: String,
    pub stats: Stats,
}

#[derive(Debug, Clone, Serialize)]
pub struct Report {
    pub decoder: String,
    pub overall: Stats,
    pub groups: Vec<GroupRow>,
}

fn stats(rs: &[&CaseResult]) -> Stats {
    let n = rs.len().max(1) as f64;
    let mut cers: Vec<f64> = rs.iter().map(|r| r.cer).collect();
    cers.sort_by(|a, b| a.total_cmp(b));
    let p90 = cers.get(((cers.len() as f64 * 0.9).ceil() as usize).saturating_sub(1)).copied().unwrap_or(0.0);
    Stats {
        count: rs.len(),
        mean_cer: rs.iter().map(|r| r.cer).sum::<f64>() / n,
        p90_cer: p90,
        mean_wer: rs.iter().map(|r| r.wer).sum::<f64>() / n,
        mean_rtf: rs.iter().map(|r| r.rtf).sum::<f64>() / n,
        errors: rs.iter().filter(|r| r.error.is_some()).count(),
    }
}

/// Aggregate per tag (`key=value`) and overall.
pub fn report(decoder: &str, results: &[CaseResult]) -> Report {
    let mut by: BTreeMap<(String, String), Vec<&CaseResult>> = BTreeMap::new();
    for r in results {
        for t in &r.tags {
            let (k, v) = t.split_once('=').unwrap_or((t.as_str(), ""));
            by.entry((k.to_string(), v.to_string())).or_default().push(r);
        }
    }
    let mut groups: Vec<GroupRow> = by.into_iter().map(|((key, value), rs)| GroupRow { key, value, stats: stats(&rs) }).collect();
    // numeric values sort numerically, others alphabetically after them
    groups.sort_by(|a, b| {
        a.key.cmp(&b.key).then_with(|| match (a.value.parse::<f64>(), b.value.parse::<f64>()) {
            (Ok(x), Ok(y)) => x.total_cmp(&y),
            (Ok(_), Err(_)) => std::cmp::Ordering::Less,
            (Err(_), Ok(_)) => std::cmp::Ordering::Greater,
            _ => a.value.cmp(&b.value),
        })
    });
    let all: Vec<&CaseResult> = results.iter().collect();
    Report { decoder: decoder.to_string(), overall: stats(&all), groups }
}

impl Report {
    pub fn to_markdown(&self) -> String {
        let pct = |x: f64| format!("{:.2}%", x * 100.0);
        let o = &self.overall;
        let mut s = format!(
            "# Decoder report: {}\n\n{} cases, mean CER {}, p90 CER {}, mean WER {}, mean RTF {:.4}, errors {}\n\n| tag | value | n | mean CER | p90 CER | mean WER | mean RTF |\n|---|---|---|---|---|---|---|\n",
            self.decoder, o.count, pct(o.mean_cer), pct(o.p90_cer), pct(o.mean_wer), o.mean_rtf, o.errors
        );
        for g in &self.groups {
            let st = &g.stats;
            s.push_str(&format!("| {} | {} | {} | {} | {} | {} | {:.4} |\n", g.key, g.value, st.count, pct(st.mean_cer), pct(st.p90_cer), pct(st.mean_wer), st.mean_rtf));
        }
        s
    }
}

/// The batch decoder (`morse-decoder::decode_file`): WAV through the audio
/// path, `.y4m` through the video front end (M6).
pub struct M2Decoder(pub morse_decoder::DecoderConfig);

impl Decoder for M2Decoder {
    fn name(&self) -> &str {
        "m2"
    }
    fn decode_file(&self, media: &Path) -> Result<String> {
        Ok(morse_decoder::decode_file(media, &self.0)?.text)
    }
}

/// The M3 streaming decoder fed in 20 ms chunks; scores the final text.
pub struct StreamingDecoder(pub morse_decoder::StreamConfig);

impl Decoder for StreamingDecoder {
    fn name(&self) -> &str {
        "m3-stream"
    }
    fn decode_file(&self, media: &Path) -> Result<String> {
        let pcm = morse_decoder::read_wav(media)?;
        let mut d = morse_decoder::StreamDecoder::new(pcm.sr, self.0);
        for c in pcm.samples.chunks((pcm.sr as usize / 50).max(1)) {
            d.push(c);
            let _ = d.poll();
        }
        let _ = d.flush();
        Ok(d.final_text().trim_end().to_string())
    }
}

/// The batch decoder with a forced (or automatic) keying medium.
pub struct MediumDecoder(pub morse_decoder::DecoderConfig, pub morse_decoder::MediumMode);

impl Decoder for MediumDecoder {
    fn name(&self) -> &str {
        match self.1 {
            morse_decoder::MediumMode::Auto => "m2",
            morse_decoder::MediumMode::Tone => "m2-tone",
            morse_decoder::MediumMode::Taps => "m5-taps",
        }
    }
    fn decode_file(&self, media: &Path) -> Result<String> {
        Ok(morse_decoder::decode_pcm_as(&morse_decoder::read_wav(media)?, &self.0, self.1).1.text)
    }
}
