use std::path::Path;

use morse_core::{encode, itu_code, timeline, EncodeOpts, KeySpan, TimingParams};
use rand::{Rng, SeedableRng};
use serde::{Deserialize, Serialize};

use crate::{frames_per_dit, render_audio, render_frames, render_taps, write_wav, write_y4m, ChannelParams, SynthError, TapParams, ToneParams, VideoParams};

/// A test-condition grid. Audio cases are wpm x snr x jitter x repeats;
/// video cases are wpm x video_fps x repeats (clean light, mild sensor noise);
/// with `taps`, keyboard-click cases are wpm x snr x jitter x repeats too
/// (`kind=taps`; SNR is the click peak over the noise std).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Matrix {
    pub name: String,
    pub seed: u64,
    /// Corpus path, relative to the matrix file (used by the CLI).
    pub corpus: Option<String>,
    /// Inclusive range of words per case.
    pub words_per_case: (usize, usize),
    pub repeats: usize,
    pub wpm: Vec<f32>,
    /// `null` = no added noise.
    pub snr_db: Vec<Option<f32>>,
    pub jitter: Vec<f32>,
    pub video_fps: Vec<f32>,
    pub tone: ToneParams,
    pub channel: ChannelParams,
    pub video: VideoParams,
    pub sr: u32,
    pub lead_s: f32,
    /// Generate tone audio cases (default true).
    pub audio: bool,
    /// Generate keyboard-click cases with these parameters. A non-zero
    /// `reverb_rt60_s` is the maximum: each case draws its own RT60 in
    /// `0..=max` from its seed.
    pub taps: Option<TapParams>,
}

impl Default for Matrix {
    fn default() -> Self {
        Self {
            name: "matrix".into(),
            seed: 0,
            corpus: None,
            words_per_case: (5, 12),
            repeats: 1,
            wpm: vec![20.0],
            snr_db: vec![None],
            jitter: vec![0.0],
            video_fps: vec![],
            tone: ToneParams::default(),
            channel: ChannelParams::default(),
            video: VideoParams { noise_std: 2.0, ..VideoParams::default() },
            sr: 8000,
            lead_s: 0.5,
            audio: true,
            taps: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CaseSpec {
    pub id: String,
    pub tags: Vec<String>,
    pub text: String,
    pub timing: TimingParams,
    pub tone: ToneParams,
    pub channel: ChannelParams,
    pub video: Option<VideoParams>,
    pub sr: u32,
    pub lead_s: f32,
    /// Keyboard clicks instead of a tone (`kind=taps`).
    #[serde(default)]
    pub taps: Option<TapParams>,
}

/// Ground truth written next to each generated media file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Truth {
    pub id: String,
    pub tags: Vec<String>,
    pub text: String,
    /// Media files, relative to the dataset directory.
    pub media: Vec<String>,
    pub spans: Vec<KeySpan>,
    pub timing: TimingParams,
    pub tone: ToneParams,
    pub channel: ChannelParams,
    pub video: Option<VideoParams>,
    pub sr: u32,
    pub lead_s: f32,
    pub duration_s: f64,
    pub warnings: Vec<String>,
    #[serde(default)]
    pub taps: Option<TapParams>,
}

fn corpus_words(corpus: &str) -> Vec<String> {
    corpus
        .split_whitespace()
        .map(|w| w.to_uppercase().chars().filter(|c| itu_code(*c).is_some()).collect::<String>())
        .filter(|w| !w.is_empty())
        .collect()
}

fn pick_text(words: &[String], range: (usize, usize), rng: &mut impl Rng) -> String {
    let (lo, hi) = (range.0.max(1), range.1.max(range.0.max(1)));
    let n = rng.gen_range(lo..=hi).min(words.len());
    let start = rng.gen_range(0..=words.len() - n);
    words[start..start + n].join(" ")
}

fn fmt_num(v: f32) -> String {
    let s = format!("{v}");
    s.replace('-', "m").replace('.', "p")
}

#[allow(clippy::too_many_arguments)]
fn taps_case(m: &Matrix, tp: &TapParams, wpm: f32, snr: Option<f32>, jit: f32, r: usize, seed: u64, text: String) -> CaseSpec {
    let snr_tag = snr.map(|s| format!("{s}")).unwrap_or("clean".into());
    // per-case room: RT60 drawn from the seed in 0..=max
    let rt60 = tp.reverb_rt60_s * ((seed >> 11) as f64 / (1u64 << 53) as f64) as f32;
    CaseSpec {
        id: format!("k-w{}-s{}-j{}-r{r}", fmt_num(wpm), snr.map(fmt_num).unwrap_or("clean".into()), fmt_num(jit)),
        tags: vec!["kind=taps".into(), format!("wpm={wpm}"), format!("snr={snr_tag}"), format!("jitter={jit}")],
        text,
        timing: TimingParams { wpm, jitter: jit, seed, ..Default::default() },
        tone: m.tone,
        channel: ChannelParams { snr_db: snr, seed: seed ^ 0x9e37_79b9, ..Default::default() },
        video: None,
        sr: m.sr,
        lead_s: m.lead_s,
        taps: Some(TapParams { seed: seed ^ 0x7a95, reverb_rt60_s: rt60, ..*tp }),
    }
}

pub fn expand_matrix(m: &Matrix, corpus: &str) -> Result<Vec<CaseSpec>, SynthError> {
    let words = corpus_words(corpus);
    if words.is_empty() {
        return Err(SynthError::InvalidParam("corpus has no encodable words".into()));
    }
    let mut rng = rand::rngs::StdRng::seed_from_u64(m.seed);
    let mut out = Vec::new();
    let reps = m.repeats.max(1);
    for r in 0..reps {
        for &wpm in &m.wpm {
            for &snr in &m.snr_db {
                for &jit in &m.jitter {
                    if let Some(tp) = &m.taps {
                        let seed: u64 = rng.gen();
                        out.push(taps_case(m, tp, wpm, snr, jit, r, seed, pick_text(&words, m.words_per_case, &mut rng)));
                    }
                    if !m.audio {
                        continue;
                    }
                    let seed: u64 = rng.gen();
                    let snr_tag = snr.map(|s| format!("{s}")).unwrap_or("clean".into());
                    out.push(CaseSpec {
                        id: format!("a-w{}-s{}-j{}-r{r}", fmt_num(wpm), snr.map(fmt_num).unwrap_or("clean".into()), fmt_num(jit)),
                        tags: vec!["kind=audio".into(), format!("wpm={wpm}"), format!("snr={snr_tag}"), format!("jitter={jit}")],
                        text: pick_text(&words, m.words_per_case, &mut rng),
                        timing: TimingParams { wpm, jitter: jit, seed, ..Default::default() },
                        tone: m.tone,
                        channel: ChannelParams { snr_db: snr, seed: seed ^ 0x9e37_79b9, ..m.channel.clone() },
                        video: None,
                        sr: m.sr,
                        lead_s: m.lead_s,
                        taps: None,
                    });
                }
            }
            for &fps in &m.video_fps {
                let seed: u64 = rng.gen();
                out.push(CaseSpec {
                    id: format!("v-w{}-f{}-r{r}", fmt_num(wpm), fmt_num(fps)),
                    tags: vec!["kind=video".into(), format!("wpm={wpm}"), format!("fps={fps}")],
                    text: pick_text(&words, m.words_per_case, &mut rng),
                    timing: TimingParams { wpm, seed, ..Default::default() },
                    tone: m.tone,
                    channel: ChannelParams::default(),
                    video: Some(VideoParams { fps, seed, ..m.video }),
                    sr: m.sr,
                    lead_s: m.lead_s,
                    taps: None,
                });
            }
        }
    }
    Ok(out)
}

/// Render one case into `out_dir` and write `<id>.truth.json`.
pub fn generate(case: &CaseSpec, out_dir: &Path) -> Result<Truth, SynthError> {
    let spans = timeline(&encode(&case.text, EncodeOpts::default())?, &case.timing)?;
    let end = spans.last().map(|s| s.start_s + s.dur_s).unwrap_or(0.0);
    let mut warnings = Vec::new();
    let mut media = Vec::new();
    match &case.video {
        None if case.taps.is_some() => {
            let tp = case.taps.as_ref().expect("checked");
            let x = render_taps(&spans, tp, &case.channel, case.sr, case.lead_s)?;
            let name = format!("{}.wav", case.id);
            write_wav(&out_dir.join(&name), &x, case.sr)?;
            media.push(name);
        }
        None => {
            let x = render_audio(&spans, &case.tone, &case.channel, case.sr, case.lead_s)?;
            let name = format!("{}.wav", case.id);
            write_wav(&out_dir.join(&name), &x, case.sr)?;
            media.push(name);
        }
        Some(v) => {
            let fpd = frames_per_dit(v.fps, case.timing.wpm);
            if fpd < 2.0 {
                warnings.push(format!("frames_per_dit<2 ({fpd:.2})"));
            }
            let frames = render_frames(&spans, v, case.lead_s)?;
            let name = format!("{}.y4m", case.id);
            write_y4m(&out_dir.join(&name), &frames, v)?;
            media.push(name);
        }
    }
    let truth = Truth {
        id: case.id.clone(),
        tags: case.tags.clone(),
        text: case.text.clone(),
        media,
        spans,
        timing: case.timing,
        tone: case.tone,
        channel: case.channel.clone(),
        video: case.video,
        sr: case.sr,
        lead_s: case.lead_s,
        duration_s: end + 2.0 * case.lead_s as f64,
        warnings,
        taps: case.taps,
    };
    let json = serde_json::to_string_pretty(&truth).map_err(|e| SynthError::InvalidParam(e.to_string()))?;
    std::fs::write(out_dir.join(format!("{}.truth.json", case.id)), json)?;
    Ok(truth)
}
