//! Live capture session: source-agnostic, fed by the host.
//!
//! The host (CLI microphone adapter, browser page, mobile binding) captures
//! audio and/or video and pushes timestamped chunks on one shared clock
//! (seconds, any origin). The session
//!
//! - keeps a rolling window (`window_s`, 30 s): audio resampled to 8 kHz
//!   mono f32; video as a grey grid (about 80 cells across) until the light
//!   is found, then only the light's brightness trace;
//! - decodes each source live with a `StreamDecoder` (the light through a
//!   tone synthesised from its brightness, as the web light link does);
//! - re-decodes the window with the batch pipeline when a source locks,
//!   locks again, changes carrier or speed, when the light is found, and on
//!   request, in a background thread. The re-decoded characters replace the
//!   live ones inside the re-decoded span only;
//! - fuses audio and video words when both carry the same keying (see
//!   `fusion`), after aligning the envelopes by cross-correlation;
//! - emits text: `final` for words that have left the window (never
//!   revised again) and `partial` for the whole text still in the window.
//!
//! Clock: a chunk's timestamp is the capture time of its first sample. The
//! sample count is the audio clock; timestamps within `clock_tolerance_s` of
//! it are jitter (the origin slews slowly toward them), later ones are a
//! dropout filled with silence (up to `max_fill_s`, beyond that the clock
//! jumps), earlier ones overlap and the repeated samples are dropped. Video
//! frames older than the previous frame are dropped; stalls are silence.
//!
//! Memory is bounded by the window: the audio ring, the grid frames or the
//! trace, and the tokens not yet final. Final text is handed to the host and
//! not kept.

mod buffers;
mod fusion;
mod redecode;
mod track;
mod video;

use std::collections::VecDeque;
use std::sync::mpsc;
use std::thread::JoinHandle;

use serde::{Deserialize, Serialize};

pub use fusion::fuse;
pub use redecode::{align_envelopes, redecode_window, Redecoded};
pub use track::Word;

use buffers::{dither, Levels, Resampler, SampleRing, ToneSynth};
use track::Track;
use video::{long_marks, same_light, trace_tone, Mode, Roi, Shape, VideoIn};

use crate::stream::{StreamConfig, StreamStats};
use crate::types::{DecoderConfig, Pcm, Status};
use crate::video::{decode_frames, Polarity, VideoConfig, VideoDecode};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// Microphone or line audio.
    Audio,
    /// Camera frames (a keyed light).
    Video,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RedecodeReason {
    /// The source locked for the first time.
    Lock,
    /// It locked again after losing the signal.
    Relock,
    /// The carrier moved.
    Carrier,
    /// The speed estimate jumped.
    Speed,
    /// The light was found.
    Light,
    /// The host asked.
    Request,
}

/// Video settings of the live session.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LiveVideoConfig {
    /// Grid width in cells.
    pub grid_w: usize,
    /// Video time between two searches for the light, seconds.
    pub discover_every_s: f64,
    /// Video needed before the first search, seconds.
    pub min_discover_s: f64,
    /// Tone the light's brightness is synthesised to, Hz.
    pub tone_hz: f32,
    /// Window of the light's levels, seconds.
    pub level_window_s: f64,
    /// Without keying for this long the light is lost and searched again.
    pub lost_after_s: f64,
}

impl Default for LiveVideoConfig {
    fn default() -> Self {
        Self { grid_w: 80, discover_every_s: 2.0, min_discover_s: 4.0, tone_hz: 700.0, level_window_s: 10.0, lost_after_s: 30.0 }
    }
}

/// Settings of a `LiveSession`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LiveConfig {
    /// Settings of the live stream decoders.
    pub stream: StreamConfig,
    /// Rolling window, seconds. Text older than this is final.
    pub window_s: f64,
    /// Session audio rate (input is resampled to it).
    pub sample_rate: u32,
    /// Re-decode the window on events.
    pub redecode: bool,
    /// Run re-decodes and the light search in a background thread (false:
    /// inline, deterministic; required on wasm32).
    pub background: bool,
    /// Wait after a lock before re-decoding, so the window has context.
    pub lock_delay_s: f64,
    /// Least time between two triggered re-decodes of a source.
    pub min_redecode_gap_s: f64,
    /// Carrier move that triggers a re-decode, Hz.
    pub carrier_change_hz: f32,
    /// Relative speed change that triggers a re-decode.
    pub speed_change: f32,
    /// Timestamp deviation treated as jitter, seconds.
    pub clock_tolerance_s: f64,
    /// Share of the jitter residual the origin moves by per chunk.
    pub clock_slew: f64,
    /// Longest dropout filled with silence, seconds.
    pub max_fill_s: f64,
    pub video: LiveVideoConfig,
    /// Fuse audio and video when both carry the same keying.
    pub fusion: bool,
    /// Largest audio/video lag searched, seconds.
    pub max_lag_s: f64,
    /// Correlation needed to call the two the same keying.
    pub min_align_corr: f32,
}

impl Default for LiveConfig {
    fn default() -> Self {
        Self {
            stream: StreamConfig::default(),
            window_s: 30.0,
            sample_rate: 8000,
            redecode: true,
            background: !cfg!(target_arch = "wasm32"),
            lock_delay_s: 3.0,
            min_redecode_gap_s: 2.0,
            carrier_change_hz: 20.0,
            speed_change: 0.2,
            clock_tolerance_s: 0.08,
            clock_slew: 0.02,
            max_fill_s: 12.0,
            video: LiveVideoConfig::default(),
            fusion: true,
            max_lag_s: 1.0,
            min_align_corr: 0.6,
        }
    }
}

/// Session output. Host contract: keep `final_text` (append every `final`)
/// and the latest `partial`; display `final_text + partial`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LiveEvent {
    /// The text still inside the window (replaces the previous partial).
    Partial {
        t: f64,
        text: String,
    },
    /// Text that left the window, to append; never revised.
    Final {
        t: f64,
        text: String,
    },
    Meta {
        t: f64,
        source: Source,
        status: Status,
        carrier_hz: Option<f32>,
        wpm: Option<f32>,
        snr_db: Option<f32>,
    },
    /// A re-decode of `start_s..end_s` (shared clock) finished; `text` is
    /// what it read (empty when it found no confident Morse).
    Redecode {
        t: f64,
        source: Source,
        reason: RedecodeReason,
        start_s: f64,
        end_s: f64,
        ok: bool,
        text: String,
    },
    /// The light was found: x, y, w, h in input pixels.
    Light {
        t: f64,
        roi: [usize; 4],
        polarity: Polarity,
    },
    /// The light stopped keying and is searched again.
    LightLost {
        t: f64,
    },
    /// Audio and video carry the same keying; video time = audio time + lag.
    Aligned {
        t: f64,
        lag_s: f64,
        corr: f32,
    },
    /// Input was missing (`gap_s > 0`, filled with silence) or repeated
    /// (`gap_s < 0`, dropped).
    Gap {
        t: f64,
        source: Source,
        gap_s: f64,
    },
}

/// Host side of the event contract, for tests and simple hosts.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LiveText {
    pub final_text: String,
    pub partial: String,
}

impl LiveText {
    pub fn apply(&mut self, evs: &[LiveEvent]) {
        for e in evs {
            match e {
                LiveEvent::Final { text, .. } => self.final_text.push_str(text),
                LiveEvent::Partial { text, .. } => self.partial = text.clone(),
                _ => {}
            }
        }
    }
    pub fn text(&self) -> String {
        format!("{}{}", self.final_text, self.partial)
    }
}

/// Buffer sizes, for tests and monitoring.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LiveStats {
    pub audio_ring: usize,
    pub audio_ring_cap: usize,
    pub video_frames: usize,
    pub video_trace: usize,
    /// Tokens held by the tracks (live, final not yet committed, re-decoded).
    pub tokens: usize,
    pub jobs_in_flight: usize,
    pub audio_stream: Option<StreamStats>,
    pub video_stream: Option<StreamStats>,
    /// Rough size of the buffers above, bytes.
    pub approx_bytes: usize,
}

// ---------------------------------------------------------------- jobs

enum Job {
    Redecode { source: Source, reason: RedecodeReason, pcm: Pcm, t0: f64, hint: Option<f32>, cfg: Box<DecoderConfig> },
    Discover { frames: Vec<Vec<u8>>, gw: usize, gh: usize, fps: f32, cfg: Box<DecoderConfig> },
    Align { a: Pcm, a_t0: f64, a_hz: f32, v: Pcm, v_t0: f64, v_hz: f32, max_lag_s: f64 },
}

enum Done {
    Redecode { source: Source, reason: RedecodeReason, t0: f64, t1: f64, res: Option<Redecoded> },
    Discover(Box<VideoDecode>),
    Align(Option<(f64, f32)>),
}

fn run(job: Job) -> Done {
    match job {
        Job::Redecode { source, reason, pcm, t0, hint, cfg } => {
            let t1 = t0 + pcm.duration_s();
            Done::Redecode { source, reason, t0, t1, res: redecode_window(&pcm, t0, hint, &cfg) }
        }
        Job::Discover { frames, gw, gh, fps, cfg } => {
            let vcfg = VideoConfig { grid_w: gw, ..Default::default() };
            Done::Discover(Box::new(decode_frames(frames.iter().map(|f| f.as_slice()), gw, gh, fps, &cfg, &vcfg)))
        }
        Job::Align { a, a_t0, a_hz, v, v_t0, v_hz, max_lag_s } => Done::Align(align_envelopes(&a, a_t0, a_hz, &v, v_t0, v_hz, max_lag_s)),
    }
}

struct Worker {
    tx: Option<mpsc::Sender<Job>>,
    rx: mpsc::Receiver<Done>,
    handle: Option<JoinHandle<()>>,
}

struct Jobs {
    worker: Option<Worker>,
    ready: VecDeque<Done>,
    in_flight: usize,
    discovering: bool,
    aligning: bool,
}

impl Jobs {
    fn new(background: bool) -> Self {
        let worker = background.then(|| {
            let (tx, jrx) = mpsc::channel::<Job>();
            let (dtx, rx) = mpsc::channel::<Done>();
            let handle = std::thread::Builder::new()
                .name("morse-live-redecode".into())
                .spawn(move || {
                    for j in jrx {
                        if dtx.send(run(j)).is_err() {
                            break;
                        }
                    }
                })
                .expect("spawn re-decode thread");
            Worker { tx: Some(tx), rx, handle: Some(handle) }
        });
        Self { worker, ready: VecDeque::new(), in_flight: 0, discovering: false, aligning: false }
    }

    fn submit(&mut self, job: Job) {
        match &self.worker {
            Some(w) => {
                self.in_flight += 1;
                w.tx.as_ref().expect("worker").send(job).expect("re-decode thread alive");
            }
            None => self.ready.push_back(run(job)),
        }
    }

    /// Finished jobs in submission order; `block` waits for all.
    fn take(&mut self, block: bool) -> Vec<Done> {
        let mut out: Vec<Done> = self.ready.drain(..).collect();
        if let Some(w) = &self.worker {
            while self.in_flight > 0 {
                let d = if block { w.rx.recv().ok() } else { w.rx.try_recv().ok() };
                let Some(d) = d else { break };
                self.in_flight -= 1;
                out.push(d);
            }
        }
        out
    }
}

impl Drop for Jobs {
    fn drop(&mut self) {
        if let Some(w) = &mut self.worker {
            w.tx.take();
            if let Some(h) = w.handle.take() {
                let _ = h.join();
            }
        }
    }
}

// ---------------------------------------------------------------- session

struct AudioIn {
    rs: Resampler,
    ring: SampleRing,
    rng: u64,
}

pub struct LiveSession {
    cfg: LiveConfig,
    audio_in: Option<AudioIn>,
    audio: Option<Track>,
    vin: Option<VideoIn>,
    video: Option<Track>,
    jobs: Jobs,
    lag: Option<(f64, f32)>,
    commit_t: f64,
    final_any: bool,
    partial: String,
    out: Vec<LiveEvent>,
}

impl LiveSession {
    pub fn new(cfg: LiveConfig) -> Self {
        Self {
            cfg,
            audio_in: None,
            audio: None,
            vin: None,
            video: None,
            jobs: Jobs::new(cfg.background),
            lag: None,
            commit_t: f64::NEG_INFINITY,
            final_any: false,
            partial: String::new(),
            out: Vec::new(),
        }
    }

    pub fn config(&self) -> &LiveConfig {
        &self.cfg
    }

    /// Latest input time on the shared clock.
    pub fn now(&self) -> f64 {
        let a = self.audio.as_ref().map_or(f64::NEG_INFINITY, |t| t.now());
        let v = self.vin.as_ref().and_then(|v| v.last_t).unwrap_or(f64::NEG_INFINITY);
        a.max(v)
    }

    /// Audio/video lag once aligned: video time = audio time + lag.
    pub fn lag_s(&self) -> Option<f64> {
        self.lag.map(|l| l.0)
    }

    /// The light (x, y, w, h in input pixels) and polarity, once found.
    pub fn light(&self) -> Option<([usize; 4], Polarity)> {
        let v = self.vin.as_ref()?;
        match &v.mode {
            Mode::Roi(r) => Some((roi_px(&v.shape, r.roi), if r.dark { Polarity::Dark } else { Polarity::Bright })),
            Mode::Grid(_) => None,
        }
    }

    pub fn stats(&self) -> LiveStats {
        let (audio_ring, audio_ring_cap) = self.audio_in.as_ref().map_or((0, 0), |a| (a.ring.len(), a.ring.capacity()));
        let (mut video_frames, mut video_trace, mut cells) = (0, 0, 0);
        if let Some(v) = &self.vin {
            cells = v.shape.gw * v.shape.gh;
            match &v.mode {
                Mode::Grid(f) => video_frames = f.len(),
                Mode::Roi(r) => video_trace = r.trace.len(),
            }
        }
        let tokens = self.audio.as_ref().map_or(0, |t| t.tokens_held()) + self.video.as_ref().map_or(0, |t| t.tokens_held());
        let audio_stream = self.audio.as_ref().map(|t| t.dec.stats());
        let video_stream = self.video.as_ref().map(|t| t.dec.stats());
        let dec_bytes = |s: Option<StreamStats>| s.map_or(0, |s| s.raw_len * 4 + s.baseband_len * 8);
        let approx_bytes = audio_ring * 4 + video_frames * cells + video_trace * 16 + tokens * 48 + dec_bytes(audio_stream) + dec_bytes(video_stream);
        LiveStats { audio_ring, audio_ring_cap, video_frames, video_trace, tokens, jobs_in_flight: self.jobs.in_flight, audio_stream, video_stream, approx_bytes }
    }

    /// Mono audio captured from shared time `t0` (first sample) at `sr`.
    /// Ignored when `sr` is outside `MIN_SAMPLE_RATE..=MAX_SAMPLE_RATE`
    /// (bindings report that as an error) or `t0` is not finite. NaN and
    /// infinite samples count as 0.
    pub fn push_audio(&mut self, t0: f64, samples: &[f32], sr: u32) {
        if samples.is_empty() || crate::types::check_sample_rate(sr).is_err() || !t0.is_finite() {
            return;
        }
        let samples = &*crate::sanitize::finite_samples(samples);
        let cfg = self.cfg;
        let out_sr = cfg.sample_rate;
        let ain = self.audio_in.get_or_insert_with(|| AudioIn {
            rs: Resampler::new(sr, out_sr),
            ring: SampleRing::new((cfg.window_s * out_sr as f64).round() as usize),
            rng: 0x2545_F491_4F6C_DD1D,
        });
        if ain.rs.in_sr != sr {
            ain.rs = Resampler::new(sr, out_sr);
        }
        let track = self.audio.get_or_insert_with(|| Track::new(Source::Audio, out_sr, &cfg, t0));
        let gap = t0 - track.now();
        let mut skip = 0usize;
        if gap > cfg.clock_tolerance_s {
            let fill = gap.min(cfg.max_fill_s);
            let n = (fill * out_sr as f64).round() as usize;
            ain.rs.reset();
            if gap > cfg.max_fill_s {
                track.origin += gap - fill;
            }
            // silence with a noise floor (see `dither`)
            let fill: Vec<f32> = (0..n).map(|_| dither(&mut ain.rng)).collect();
            ain.ring.push(&fill);
            track.push(&fill, &cfg, &mut self.out);
            if gap > cfg.max_fill_s {
                ain.ring.restart_at(track.n);
            }
            let end = track.now();
            track.note_gap(end - gap.min(cfg.max_fill_s), end);
            self.out.push(LiveEvent::Gap { t: t0, source: Source::Audio, gap_s: gap });
        } else if gap < -cfg.clock_tolerance_s {
            skip = (-gap * out_sr as f64).round() as usize;
            self.out.push(LiveEvent::Gap { t: t0, source: Source::Audio, gap_s: gap });
        } else {
            track.origin += cfg.clock_slew * gap;
        }
        let x = ain.rs.process(samples);
        if skip < x.len() {
            ain.ring.push(&x[skip..]);
            track.push(&x[skip..], &cfg, &mut self.out);
        }
        self.step();
    }

    /// A grey (luma) frame, `width * height` bytes, captured at shared time `t`.
    pub fn push_frame(&mut self, t: f64, luma: &[u8], width: usize, height: usize) {
        if width < 3 || height < 3 || luma.len() < width * height || !t.is_finite() {
            return;
        }
        let cfg = self.cfg;
        let shape = Shape::new(width, height, cfg.video.grid_w);
        let vin = self.vin.get_or_insert_with(|| VideoIn::new(shape));
        if vin.shape != shape {
            *vin = VideoIn::new(shape);
        }
        if vin.last_t.is_some_and(|l| t <= l) {
            return;
        }
        vin.note_frame(t);
        let g = shape.grid(luma);
        let fps = vin.fps();
        let mut lost = false;
        let mut flip = false;
        match &mut vin.mode {
            Mode::Grid(frames) => {
                frames.push_back((t, g));
                while frames.front().is_some_and(|f| f.0 < t - cfg.window_s) {
                    frames.pop_front();
                }
                let span = t - frames.front().map_or(t, |f| f.0);
                if !self.jobs.discovering && t >= vin.next_discover && span >= cfg.video.min_discover_s {
                    vin.next_discover = t + cfg.video.discover_every_s;
                    self.jobs.discovering = true;
                    let frames = frames.iter().map(|f| f.1.clone()).collect();
                    self.jobs.submit(Job::Discover { frames, gw: shape.gw, gh: shape.gh, fps, cfg: Box::new(cfg.stream.decoder) });
                }
            }
            Mode::Roi(r) => {
                let b = shape.roi_mean(&g, r.roi);
                r.trace.push_back((t, b));
                while r.trace.front().is_some_and(|f| f.0 < t - cfg.window_s) {
                    r.trace.pop_front();
                }
                if t - r.levels_t >= 0.5 {
                    let w: Vec<f32> = r.trace.iter().filter(|p| p.0 >= t - cfg.video.level_window_s).map(|p| p.1).collect();
                    r.levels = Levels::of(&w);
                    r.levels_t = t;
                }
                let lv = r.levels;
                if lv.is_some_and(|l| l.keyed()) {
                    r.keyed_t = t;
                }
                let a = lv.map_or(0.0, |l| l.amp(b, r.dark));
                let (x, gap) = r.synth.push(t, a);
                if let Some(track) = &mut self.video {
                    // track and synthesiser count the same samples: only a
                    // stall beyond `max_fill_s` moves the origin
                    track.origin = r.synth.origin;
                    track.push(&x, &cfg, &mut self.out);
                }
                if let Some(g) = gap {
                    if let Some(track) = &mut self.video {
                        track.note_gap(t - g.min(cfg.max_fill_s), t);
                    }
                    self.out.push(LiveEvent::Gap { t, source: Source::Video, gap_s: g });
                }
                lost = t - r.keyed_t > cfg.video.lost_after_s;
                // the search reads polarity from a few seconds; recheck it on
                // the growing trace until word gaps settle it
                if !r.pol_settled && t - r.pol_checked_t >= cfg.video.discover_every_s {
                    r.pol_checked_t = t;
                    if let Some((bright, dark)) = lv.and_then(|l| long_marks(&r.trace, &l)) {
                        let (cur, other) = if r.dark { (dark, bright) } else { (bright, dark) };
                        if cur >= 2 && other == 0 {
                            flip = true;
                        } else if other >= 2 && cur == 0 {
                            r.pol_settled = true;
                        }
                    }
                }
            }
        }
        if flip {
            self.flip_polarity();
            self.step();
            return;
        }
        if lost {
            vin.mode = Mode::Grid(VecDeque::new());
            vin.next_discover = t + cfg.video.discover_every_s;
            if let Some(track) = &mut self.video {
                track.flush(&cfg, &mut self.out);
            }
            self.out.push(LiveEvent::LightLost { t });
        }
        self.step();
    }

    /// Re-decode the window of every source now (the host's button).
    pub fn request_redecode(&mut self) {
        let now = self.now();
        for s in [Source::Audio, Source::Video] {
            if let Some(t) = self.track_mut(s) {
                t.fired(now);
            }
            self.submit_redecode(s, RedecodeReason::Request);
        }
    }

    /// Events since the last call (finished background work included).
    pub fn poll(&mut self) -> Vec<LiveEvent> {
        self.collect(false);
        self.commit(self.now() - self.cfg.window_s);
        std::mem::take(&mut self.out)
    }

    /// Wait for the background work in flight and apply it.
    pub fn sync(&mut self) {
        self.collect(true);
        self.commit(self.now() - self.cfg.window_s);
    }

    /// End of input: flush the decoders, wait for the background work, and
    /// make everything final.
    pub fn finish(&mut self) -> Vec<LiveEvent> {
        let cfg = self.cfg;
        // triggers still waiting for context fire now: the window will not grow
        if cfg.redecode {
            for s in [Source::Audio, Source::Video] {
                if let Some(r) = self.track_mut(s).and_then(|t| t.take_pending()) {
                    self.submit_redecode(s, r);
                }
            }
        }
        for t in [self.audio.as_mut(), self.video.as_mut()].into_iter().flatten() {
            t.flush(&cfg, &mut self.out);
        }
        self.collect(true);
        self.commit(f64::INFINITY);
        std::mem::take(&mut self.out)
    }

    fn track_mut(&mut self, s: Source) -> Option<&mut Track> {
        match s {
            Source::Audio => self.audio.as_mut(),
            Source::Video => self.video.as_mut(),
        }
    }

    fn step(&mut self) {
        self.collect(false);
        if self.cfg.redecode {
            let cfg = self.cfg;
            for s in [Source::Audio, Source::Video] {
                if let Some(r) = self.track_mut(s).and_then(|t| t.due(&cfg)) {
                    self.submit_redecode(s, r);
                }
            }
        }
        self.commit(self.now() - self.cfg.window_s);
    }

    /// The window of a source as PCM, its start time and carrier hint.
    fn window_pcm(&self, s: Source) -> Option<(Pcm, f64, Option<f32>)> {
        let sr = self.cfg.sample_rate;
        match s {
            Source::Audio => {
                let (ain, t) = (self.audio_in.as_ref()?, self.audio.as_ref()?);
                let (start, x) = ain.ring.snapshot();
                (!x.is_empty()).then(|| (Pcm { sr, samples: x }, t.origin + start as f64 / sr as f64, t.carrier))
            }
            Source::Video => {
                let Mode::Roi(r) = &self.vin.as_ref()?.mode else { return None };
                let (x, t0) = trace_tone(&r.trace, r.dark, sr, self.cfg.video.tone_hz, self.cfg.max_fill_s)?;
                Some((Pcm { sr, samples: x }, t0, Some(self.cfg.video.tone_hz)))
            }
        }
    }

    fn submit_redecode(&mut self, source: Source, reason: RedecodeReason) {
        if let Some((pcm, t0, hint)) = self.window_pcm(source) {
            self.jobs.submit(Job::Redecode { source, reason, pcm, t0, hint, cfg: Box::new(self.cfg.stream.decoder) });
        }
    }

    fn submit_align(&mut self) {
        if !self.cfg.fusion || self.jobs.aligning {
            return;
        }
        let (Some((a, a_t0, a_hz)), Some((v, v_t0, v_hz))) = (self.window_pcm(Source::Audio), self.window_pcm(Source::Video)) else {
            return;
        };
        let Some(a_hz) = a_hz else { return };
        self.jobs.aligning = true;
        self.jobs.submit(Job::Align { a, a_t0, a_hz, v, v_t0, v_hz: v_hz.unwrap_or(self.cfg.video.tone_hz), max_lag_s: self.cfg.max_lag_s });
    }

    fn collect(&mut self, block: bool) {
        // results can submit more work (alignment after a re-decode)
        loop {
            let done = self.jobs.take(block);
            if done.is_empty() {
                break;
            }
            for d in done {
                self.apply_done(d);
            }
            if !block && self.jobs.ready.is_empty() {
                break;
            }
        }
    }

    fn apply_done(&mut self, d: Done) {
        let now = self.now();
        match d {
            Done::Redecode { source, reason, t0, t1, res } => {
                let mut text = String::new();
                if let (Some(r), Some(track)) = (&res, self.track_mut(source)) {
                    track.set_override(r);
                    text = r.tokens.iter().map(|t| t.text.as_str()).collect();
                }
                self.out.push(LiveEvent::Redecode { t: now, source, reason, start_s: t0, end_s: t1, ok: res.is_some(), text });
                if res.is_some() && self.audio.is_some() && self.video.is_some() {
                    self.submit_align();
                }
            }
            Done::Discover(res) => {
                self.jobs.discovering = false;
                self.on_discover(&res);
            }
            Done::Align(res) => {
                self.jobs.aligning = false;
                if let Some((lag, corr)) = res.filter(|r| r.1 >= self.cfg.min_align_corr) {
                    self.lag = Some((lag, corr));
                    self.out.push(LiveEvent::Aligned { t: now, lag_s: lag, corr });
                }
            }
        }
    }

    fn on_discover(&mut self, res: &VideoDecode) {
        let cfg = self.cfg;
        let Some(vin) = self.vin.as_mut() else { return };
        let Mode::Grid(frames) = &vin.mode else { return };
        let found = match (res.video.roi, res.video.polarity) {
            (Some(roi), Some(pol)) if res.result.status == Status::Ok && !res.result.text.trim().is_empty() && !frames.is_empty() => Some((roi, pol == Polarity::Dark)),
            _ => None,
        };
        // accept a light once two searches in a row agree on it
        let prev = std::mem::replace(&mut vin.candidate, found);
        let Some((roi, dark)) = found.filter(|f| prev.is_some_and(|p| same_light(p, *f))) else {
            if found.is_some() {
                // look again soon
                vin.next_discover = vin.next_discover.min(vin.last_t.unwrap_or(0.0) + 0.5 * cfg.video.discover_every_s);
            }
            return;
        };
        vin.candidate = None;
        let pol = if dark { Polarity::Dark } else { Polarity::Bright };
        let trace: VecDeque<(f64, f32)> = frames.iter().map(|(t, g)| (*t, vin.shape.roi_mean(g, roi))).collect();
        let t_first = trace.front().expect("frames").0;
        let t_last = trace.back().expect("frames").0;
        let w: Vec<f32> = trace.iter().filter(|p| p.0 >= t_last - cfg.video.level_window_s).map(|p| p.1).collect();
        let levels = Levels::of(&w);
        let mut synth = ToneSynth::new(t_first, cfg.sample_rate, cfg.video.tone_hz, cfg.max_fill_s);
        let mut x = Vec::new();
        for &(t, b) in &trace {
            x.extend(synth.push(t, levels.map_or(0.0, |l| l.amp(b, dark))).0);
        }
        let px = roi_px(&vin.shape, roi);
        vin.mode = Mode::Roi(Box::new(Roi { roi, dark, trace, levels, levels_t: t_last, synth, keyed_t: t_last, pol_settled: false, pol_checked_t: t_last }));
        match &mut self.video {
            Some(tr) => tr.restart(&cfg, t_first, &mut self.out),
            None => self.video = Some(Track::new(Source::Video, cfg.sample_rate, &cfg, t_first)),
        }
        let tr = self.video.as_mut().expect("video track");
        tr.push(&x, &cfg, &mut self.out);
        self.out.push(LiveEvent::Light { t: t_last, roi: px, polarity: pol });
        if cfg.redecode {
            tr.fired(t_last);
            self.submit_redecode(Source::Video, RedecodeReason::Light);
        }
    }

    /// The light's polarity was wrong: rebuild its tone from the trace in
    /// the other polarity and restart the video track on it.
    fn flip_polarity(&mut self) {
        let cfg = self.cfg;
        let Some(vin) = self.vin.as_mut() else { return };
        let shape = vin.shape;
        let Mode::Roi(r) = &mut vin.mode else { return };
        r.dark = !r.dark;
        r.pol_settled = true;
        let Some(t_first) = r.trace.front().map(|p| p.0) else { return };
        let t_last = r.trace.back().map_or(t_first, |p| p.0);
        let mut synth = ToneSynth::new(t_first, cfg.sample_rate, cfg.video.tone_hz, cfg.max_fill_s);
        let mut x = Vec::new();
        for &(t, b) in &r.trace {
            x.extend(synth.push(t, r.levels.map_or(0.0, |l| l.amp(b, r.dark))).0);
        }
        r.synth = synth;
        let pol = if r.dark { Polarity::Dark } else { Polarity::Bright };
        let px = roi_px(&shape, r.roi);
        match &mut self.video {
            Some(tr) => tr.reset_from(&cfg, t_first),
            None => self.video = Some(Track::new(Source::Video, cfg.sample_rate, &cfg, t_first)),
        }
        let tr = self.video.as_mut().expect("video track");
        tr.push(&x, &cfg, &mut self.out);
        self.out.push(LiveEvent::Light { t: t_last, roi: px, polarity: pol });
        if cfg.redecode {
            tr.fired(t_last);
            self.submit_redecode(Source::Video, RedecodeReason::Light);
        }
    }

    /// The words not yet final: one source, or both fused (audio clock).
    pub fn words(&self) -> Vec<Word> {
        let wa = self.audio.as_ref().map(|t| t.words()).unwrap_or_default();
        let mut wv = self.video.as_ref().map(|t| t.words()).unwrap_or_default();
        let mut ws = if wa.is_empty() {
            wv
        } else if wv.is_empty() {
            wa
        } else if let (Some((lag, _)), true) = (self.lag, self.cfg.fusion) {
            for w in &mut wv {
                w.start_s -= lag;
                w.end_s -= lag;
            }
            fuse(&wa, &wv)
        } else {
            // two different messages (or not aligned yet): the one with more text
            let n = |w: &[Word]| w.iter().map(|w| w.valid_chars()).sum::<usize>();
            if n(&wv) > n(&wa) {
                wv
            } else {
                wa
            }
        };
        ws.retain(|w| w.end_s > self.commit_t);
        ws
    }

    /// Words that ended before `limit` become final; the rest is partial.
    fn commit(&mut self, limit: f64) {
        let ws = self.words();
        let k = ws.iter().take_while(|w| w.end_s < limit).count();
        let now = self.now();
        if k > 0 {
            let mut text = String::new();
            for w in &ws[..k] {
                if self.final_any || !text.is_empty() {
                    text.push(' ');
                }
                text.push_str(&w.text);
            }
            self.final_any = true;
            self.commit_t = ws[..k].iter().map(|w| w.end_s).fold(self.commit_t, f64::max);
            let ct = self.commit_t;
            for s in [Source::Audio, Source::Video] {
                if let Some(t) = self.track_mut(s) {
                    t.prune(ct);
                }
            }
            self.out.push(LiveEvent::Final { t: now, text });
        }
        let rest: Vec<&str> = ws[k..].iter().map(|w| w.text.as_str()).collect();
        let mut p = rest.join(" ");
        if self.final_any && !p.is_empty() {
            p.insert(0, ' ');
        }
        if p != self.partial {
            self.partial = p.clone();
            self.out.push(LiveEvent::Partial { t: now, text: p });
        }
    }
}

fn roi_px(s: &Shape, roi: [usize; 4]) -> [usize; 4] {
    roi.map(|v| v * s.cell)
}
