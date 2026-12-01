use std::path::Path;

use morse_core::{american_code, american_timeline, encode, encode_with, itu_code, timeline, CodeTable, EncodeOpts, KeySpan, TimingParams};
use rand::{Rng, SeedableRng};
use serde::{Deserialize, Serialize};

use crate::{
    frames_per_dit, render_audio, render_frames, render_taps, write_wav, write_y4m, ChannelParams,
    SynthError, TapParams, ToneParams, VideoParams,
};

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
    /// Named video conditions. Each one overrides fields of `video` (JSON
    /// object, e.g. `{"invert": true}`); when the list is not empty, video
    /// cases are wpm x video_fps x conditions x repeats, tagged `cond=<name>`.
    pub video_conditions: Vec<VideoCondition>,
    pub sr: u32,
    pub lead_s: f32,
    /// Channel conditions (fading, QRM, drift, impulses). Each audio cell
    /// is generated once per condition, tagged `cond=<name>`; empty: the
    /// single `channel` above, untagged.
    pub conditions: Vec<Condition>,
    /// Generate tone audio cases (default true).
    pub audio: bool,
    /// Generate keyboard-click cases with these parameters. A non-zero
    /// `reverb_rt60_s` is the maximum: each case draws its own RT60 in
    /// `0..=max` from its seed.
    pub taps: Option<TapParams>,
    /// Code table for every case (`morse_core::TABLES` id, e.g.
    /// `"cyrillic-ru"`; `"american"` also uses American Morse timing).
    /// Default: ITU Latin.
    pub table: Option<String>,
}

/// A named channel condition of a matrix.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Condition {
    pub name: String,
    /// Channel impairments; `snr_db` and `seed` come from the cell.
    pub channel: ChannelParams,
    /// Linear carrier drift of the wanted signal.
    pub drift_hz_per_s: f32,
}

/// One named set of overrides of the matrix's video parameters.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VideoCondition {
    pub name: String,
    #[serde(default)]
    pub set: serde_json::Map<String, serde_json::Value>,
}

impl VideoCondition {
    /// `base` with this condition's overrides applied.
    pub fn apply(&self, base: &VideoParams) -> Result<VideoParams, SynthError> {
        let mut v =
            serde_json::to_value(base).map_err(|e| SynthError::InvalidParam(e.to_string()))?;
        let obj = v.as_object_mut().expect("struct serialises to an object");
        for (k, x) in &self.set {
            if !obj.contains_key(k) {
                return Err(SynthError::InvalidParam(format!(
                    "video condition {}: unknown field {k}",
                    self.name
                )));
            }
            obj.insert(k.clone(), x.clone());
        }
        serde_json::from_value(v)
            .map_err(|e| SynthError::InvalidParam(format!("video condition {}: {e}", self.name)))
    }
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
            video: VideoParams {
                noise_std: 2.0,
                ..VideoParams::default()
            },
            video_conditions: vec![],
            sr: 8000,
            lead_s: 0.5,
            conditions: vec![],
            audio: true,
            taps: None,
            table: None,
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
    /// Code table id (default ITU Latin); `"american"` uses American
    /// Morse codes and timing.
    #[serde(default)]
    pub table: Option<String>,
}

/// Key spans of a case's text in its table.
pub fn case_spans(case: &CaseSpec) -> Result<Vec<KeySpan>, SynthError> {
    match case.table.as_deref() {
        None | Some("itu") => Ok(timeline(&encode(&case.text, EncodeOpts::default())?, &case.timing)?),
        Some("american") => Ok(american_timeline(&case.text, &case.timing)?),
        Some(id) => {
            let t = CodeTable::builtin(id).ok_or_else(|| SynthError::InvalidParam(format!("unknown table {id}")))?;
            Ok(timeline(&encode_with(&case.text, &t, None, false)?, &case.timing)?)
        }
    }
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

fn corpus_words(corpus: &str, table: Option<&str>) -> Vec<String> {
    let t = table.filter(|t| *t != "itu" && *t != "american").and_then(CodeTable::builtin);
    corpus
        .split_whitespace()
        .map(|w| match (&t, table) {
            (Some(t), _) => t.normalize(w).chars().filter(|c| t.code_of(&c.to_string()).is_some()).collect::<String>(),
            (None, Some("american")) => w.to_uppercase().chars().filter(|c| american_code(*c).is_some()).collect::<String>(),
            _ => w.to_uppercase().chars().filter(|c| itu_code(*c).is_some()).collect::<String>(),
        })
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
fn taps_case(
    m: &Matrix,
    tp: &TapParams,
    wpm: f32,
    snr: Option<f32>,
    jit: f32,
    r: usize,
    seed: u64,
    text: String,
) -> CaseSpec {
    let snr_tag = snr.map(|s| format!("{s}")).unwrap_or("clean".into());
    // per-case room: RT60 drawn from the seed in 0..=max
    let rt60 = tp.reverb_rt60_s * ((seed >> 11) as f64 / (1u64 << 53) as f64) as f32;
    CaseSpec {
        table: None,
        id: format!(
            "k-w{}-s{}-j{}-r{r}",
            fmt_num(wpm),
            snr.map(fmt_num).unwrap_or("clean".into()),
            fmt_num(jit)
        ),
        tags: vec![
            "kind=taps".into(),
            format!("wpm={wpm}"),
            format!("snr={snr_tag}"),
            format!("jitter={jit}"),
        ],
        text,
        timing: TimingParams {
            wpm,
            jitter: jit,
            seed,
            ..Default::default()
        },
        tone: m.tone,
        channel: ChannelParams {
            snr_db: snr,
            seed: seed ^ 0x9e37_79b9,
            ..Default::default()
        },
        video: None,
        sr: m.sr,
        lead_s: m.lead_s,
        taps: Some(TapParams {
            seed: seed ^ 0x7a95,
            reverb_rt60_s: rt60,
            ..*tp
        }),
    }
}

pub fn expand_matrix(m: &Matrix, corpus: &str) -> Result<Vec<CaseSpec>, SynthError> {
    let words = corpus_words(corpus, m.table.as_deref());
    if words.is_empty() {
        return Err(SynthError::InvalidParam(
            "corpus has no encodable words".into(),
        ));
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
                        out.push(taps_case(
                            m,
                            tp,
                            wpm,
                            snr,
                            jit,
                            r,
                            seed,
                            pick_text(&words, m.words_per_case, &mut rng),
                        ));
                    }
                    if !m.audio {
                        continue;
                    }
                    let snr_tag = snr.map(|s| format!("{s}")).unwrap_or("clean".into());
                    let base_id = format!(
                        "a-w{}-s{}-j{}",
                        fmt_num(wpm),
                        snr.map(fmt_num).unwrap_or("clean".into()),
                        fmt_num(jit)
                    );
                    let tags = vec![
                        "kind=audio".into(),
                        format!("wpm={wpm}"),
                        format!("snr={snr_tag}"),
                        format!("jitter={jit}"),
                    ];
                    if m.conditions.is_empty() {
                        let seed: u64 = rng.gen();
                        out.push(CaseSpec {
        table: None,
                            id: format!("{base_id}-r{r}"),
                            tags: tags.clone(),
                            text: pick_text(&words, m.words_per_case, &mut rng),
                            timing: TimingParams {
                                wpm,
                                jitter: jit,
                                seed,
                                ..Default::default()
                            },
                            tone: m.tone,
                            channel: ChannelParams {
                                snr_db: snr,
                                seed: seed ^ 0x9e37_79b9,
                                ..m.channel.clone()
                            },
                            video: None,
                            sr: m.sr,
                            lead_s: m.lead_s,
                            taps: None,
                        });
                    }
                    for c in &m.conditions {
                        let seed: u64 = rng.gen();
                        let mut tags = tags.clone();
                        tags.push(format!("cond={}", c.name));
                        out.push(CaseSpec {
        table: None,
                            id: format!("{base_id}-c{}-r{r}", c.name),
                            tags,
                            text: pick_text(&words, m.words_per_case, &mut rng),
                            timing: TimingParams {
                                wpm,
                                jitter: jit,
                                seed,
                                ..Default::default()
                            },
                            tone: ToneParams {
                                drift_hz_per_s: c.drift_hz_per_s,
                                ..m.tone
                            },
                            channel: ChannelParams {
                                snr_db: snr,
                                seed: seed ^ 0x9e37_79b9,
                                ..c.channel.clone()
                            },
                            video: None,
                            sr: m.sr,
                            lead_s: m.lead_s,
                            taps: None,
                        });
                    }
                }
            }
            for &fps in &m.video_fps {
                for c in &m.video_conditions {
                    let seed: u64 = rng.gen();
                    let v = c.apply(&m.video)?;
                    out.push(CaseSpec {
        table: None,
                        id: format!("v-{}-w{}-f{}-r{r}", c.name, fmt_num(wpm), fmt_num(fps)),
                        tags: vec![
                            "kind=video".into(),
                            format!("wpm={wpm}"),
                            format!("fps={fps}"),
                            format!("cond={}", c.name),
                        ],
                        text: pick_text(&words, m.words_per_case, &mut rng),
                        timing: TimingParams {
                            wpm,
                            seed,
                            ..Default::default()
                        },
                        tone: m.tone,
                        channel: ChannelParams::default(),
                        video: Some(VideoParams { fps, seed, ..v }),
                        sr: m.sr,
                        lead_s: m.lead_s,
                        taps: None,
                    });
                }
                if !m.video_conditions.is_empty() {
                    continue;
                }
                let seed: u64 = rng.gen();
                out.push(CaseSpec {
        table: None,
                    id: format!("v-w{}-f{}-r{r}", fmt_num(wpm), fmt_num(fps)),
                    tags: vec![
                        "kind=video".into(),
                        format!("wpm={wpm}"),
                        format!("fps={fps}"),
                    ],
                    text: pick_text(&words, m.words_per_case, &mut rng),
                    timing: TimingParams {
                        wpm,
                        seed,
                        ..Default::default()
                    },
                    tone: m.tone,
                    channel: ChannelParams::default(),
                    video: Some(VideoParams {
                        fps,
                        seed,
                        ..m.video
                    }),
                    sr: m.sr,
                    lead_s: m.lead_s,
                    taps: None,
                });
            }
        }
    }
    for c in &mut out {
        c.table = m.table.clone();
    }
    Ok(out)
}

/// Render one case into `out_dir` and write `<id>.truth.json`.
pub fn generate(case: &CaseSpec, out_dir: &Path) -> Result<Truth, SynthError> {
    let spans = case_spans(case)?;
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
    let json = serde_json::to_string_pretty(&truth)
        .map_err(|e| SynthError::InvalidParam(e.to_string()))?;
    std::fs::write(out_dir.join(format!("{}.truth.json", case.id)), json)?;
    Ok(truth)
}
