//! S1v: video front end. Frames (Y4M or raw luma) -> a keying envelope for
//! the S2+ path, with the light's position, polarity and the frame-rate limit.
//!
//! Steps, after the light-link camera page (`web/light/camera.html`):
//! 1. Each frame is box-averaged to a grid of about 80 cells across.
//! 2. Discovery works on the grid divided by the frame's background (trimmed
//!    mean of the middle half of the cells), so auto-exposure and global
//!    flicker scale away. Every 3x3-cell spot is scored in 2 s and 6 s
//!    windows by its keying envelope: two levels (two-means) at least
//!    3 grey levels apart, both in use, most frames near one of them, at
//!    least 6 switches, and runs of both levels of more than one length
//!    (Morse mixes 1- and 3-unit marks, 1-, 3- and 7-unit gaps; a blinker or
//!    a flicker beat repeats one period). A steady lamp has no span; noise,
//!    drift and sinusoidal flicker fill the levels in between.
//! 3. The best spots (up to 4 distinct lights) are followed through the
//!    whole clip, forward and back from their window: each frame moves to
//!    the centre of the connected cells, within 5 cells, that differ most
//!    from the last frame in which the light was at its low level (a
//!    difference ignores what stays put). The radius grows while the light
//!    stays low, since it may move unseen through a word gap.
//! 4. The followed spot's raw brightness is detrended per key state: in
//!    each state it is a linear function of the frame background and of the
//!    spot's own rows (rolling-shutter flicker bands), fitted by least
//!    squares on the frames clearly in that state. The envelope is the
//!    position between the two predicted levels.
//! 5. Both polarities of each candidate are decoded by the audio pipeline
//!    from S2 on (the envelope, linearly interpolated between frame centres
//!    to 1 kHz, is the baseband). The winner has the best status and timing
//!    fit, plus two penalties: key-down runs longer than 5 dits (the wrong
//!    polarity turns word gaps into marks) and fewer characters than the
//!    best candidate (a light lost for part of the clip).
//!
//! Frame-rate limit: a dit needs at least 2 frames, so the highest reliable
//! speed is `max_wpm = 1.2 * fps / 2 = 0.6 * fps` (18 WPM at 30 fps, 36 at 60).

use std::io::{BufRead, BufReader, Read};
use std::path::Path;

use rustfft::num_complex::Complex;
use serde::{Deserialize, Serialize};

use crate::frontend::{Baseband, Carrier};
use crate::pipeline::decode_carrier;
use crate::types::{DecodeError, DecodeResult, DecoderConfig, Status};

/// Frames per dit below which decoding is not reliable.
pub const MIN_FRAMES_PER_DIT: f32 = 2.0;

/// Highest reliably decodable speed at `fps`: `1.2 * fps / MIN_FRAMES_PER_DIT`.
pub fn max_wpm(fps: f32) -> f32 {
    1.2 * fps / MIN_FRAMES_PER_DIT
}

// ---------------------------------------------------------------- Y4M

/// Parsed `YUV4MPEG2` stream header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Y4mHeader {
    pub width: usize,
    pub height: usize,
    pub fps_num: u32,
    pub fps_den: u32,
    /// Colour space tag (`C...`), `420jpeg` when absent.
    pub colorspace: String,
}

impl Y4mHeader {
    pub fn fps(&self) -> f32 {
        self.fps_num as f32 / self.fps_den.max(1) as f32
    }

    /// Bytes of chroma (and alpha) planes after the luma plane of each frame.
    pub fn extra_plane_bytes(&self) -> Result<usize, DecodeError> {
        let (w, h) = (self.width, self.height);
        let cs = self.colorspace.as_str();
        let n = match cs {
            "mono" => Some(0),
            "420" | "420jpeg" | "420paldv" | "420mpeg2" => w.div_ceil(2).checked_mul(h.div_ceil(2)).and_then(|p| p.checked_mul(2)),
            "422" => w.div_ceil(2).checked_mul(h).and_then(|p| p.checked_mul(2)),
            "444" => w.checked_mul(h).and_then(|p| p.checked_mul(2)),
            "444alpha" => w.checked_mul(h).and_then(|p| p.checked_mul(3)),
            "411" => w.div_ceil(4).checked_mul(h).and_then(|p| p.checked_mul(2)),
            _ => return Err(DecodeError::Unsupported(format!("y4m colour space {cs} (8-bit 420/422/444/411/mono only)"))),
        };
        n.ok_or_else(|| bad(format!("frame size {w}x{h} overflows")))
    }
}

fn bad(msg: impl Into<String>) -> DecodeError {
    DecodeError::Unsupported(format!("y4m: {}", msg.into()))
}

/// Largest frame width and height accepted, pixels.
pub const MAX_VIDEO_DIM: usize = 8192;

/// Parse the header line (without the trailing newline). Frames larger
/// than `MAX_VIDEO_DIM` either way are refused.
pub fn parse_y4m_header(line: &str) -> Result<Y4mHeader, DecodeError> {
    let mut it = line.split(' ').filter(|t| !t.is_empty());
    if it.next() != Some("YUV4MPEG2") {
        return Err(bad("missing YUV4MPEG2 signature"));
    }
    let (mut w, mut h, mut fps, mut cs) = (None, None, None, "420jpeg".to_string());
    for t in it {
        let (tag, v) = t.split_at(1);
        match tag {
            "W" => w = v.parse::<usize>().ok(),
            "H" => h = v.parse::<usize>().ok(),
            "F" => {
                let (a, b) = v.split_once(':').ok_or_else(|| bad(format!("frame rate {v}")))?;
                let (a, b) = (a.parse::<u32>().map_err(|_| bad(format!("frame rate {v}")))?, b.parse::<u32>().map_err(|_| bad(format!("frame rate {v}")))?);
                if a == 0 || b == 0 {
                    return Err(bad(format!("frame rate {v}")));
                }
                fps = Some((a, b));
            }
            "C" => cs = v.to_string(),
            _ => {} // interlacing, aspect, extensions: not needed
        }
    }
    let (width, height) = match (w, h) {
        (Some(w), Some(h)) if w > 0 && h > 0 => (w, h),
        _ => return Err(bad("missing or zero W/H")),
    };
    if width > MAX_VIDEO_DIM || height > MAX_VIDEO_DIM {
        return Err(bad(format!("frame size {width}x{height} is over the {MAX_VIDEO_DIM}x{MAX_VIDEO_DIM} limit")));
    }
    let (fps_num, fps_den) = fps.ok_or_else(|| bad("missing frame rate F"))?;
    let hd = Y4mHeader { width, height, fps_num, fps_den, colorspace: cs };
    hd.extra_plane_bytes()?;
    Ok(hd)
}

/// Frame-by-frame Y4M reader that keeps only the luma plane.
pub struct Y4mReader<R: Read> {
    r: BufReader<R>,
    pub header: Y4mHeader,
    luma: Vec<u8>,
    skip: Vec<u8>,
}

impl<R: Read> Y4mReader<R> {
    pub fn new(r: R) -> Result<Self, DecodeError> {
        let mut r = BufReader::new(r);
        let mut line = Vec::new();
        r.read_until(b'\n', &mut line)?;
        if line.last() != Some(&b'\n') {
            return Err(bad("truncated header"));
        }
        line.pop();
        let header = parse_y4m_header(std::str::from_utf8(&line).map_err(|_| bad("header is not text"))?)?;
        let skip = vec![0u8; header.extra_plane_bytes()?];
        let luma = vec![0u8; header.width * header.height];
        Ok(Self { r, header, luma, skip })
    }

    /// The next frame's luma plane (`width * height` bytes), `None` at the end.
    pub fn next_luma(&mut self) -> Result<Option<&[u8]>, DecodeError> {
        let mut line = Vec::new();
        if self.r.read_until(b'\n', &mut line)? == 0 {
            return Ok(None);
        }
        if !line.starts_with(b"FRAME") || line.last() != Some(&b'\n') {
            return Err(bad("expected FRAME"));
        }
        let trunc = |e: std::io::Error| if e.kind() == std::io::ErrorKind::UnexpectedEof { bad("truncated frame") } else { e.into() };
        self.r.read_exact(&mut self.luma).map_err(trunc)?;
        self.r.read_exact(&mut self.skip).map_err(trunc)?;
        Ok(Some(&self.luma))
    }
}

// ---------------------------------------------------------------- output

/// Which brightness state is key down.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Polarity {
    /// Light on = key down.
    Bright,
    /// Light off = key down (inverted).
    Dark,
}

/// What the video front end found.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VideoMeta {
    pub width: usize,
    pub height: usize,
    pub fps: f32,
    pub frames: usize,
    /// Light region in source pixels at discovery: x, y, w, h.
    pub roi: Option<[usize; 4]>,
    /// Largest distance the followed spot moved from where it was found, px.
    pub moved_px: f32,
    pub polarity: Option<Polarity>,
    /// Highest reliable speed at this frame rate, `0.6 * fps` (2 frames per dit).
    pub max_wpm: f32,
    /// Frames per dit at the decoded speed.
    pub frames_per_dit: Option<f32>,
    /// The decoded speed is above `max_wpm`: the text is a guess.
    pub speed_exceeds_frame_rate: bool,
    /// Light span over the residual noise of its trace, dB.
    pub video_snr_db: Option<f32>,
    /// Candidate spots decoded.
    pub candidates: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VideoDecode {
    #[serde(flatten)]
    pub result: DecodeResult,
    pub video: VideoMeta,
}

/// Video front-end settings.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VideoConfig {
    /// Target grid width in cells (cells are square, whole pixels).
    pub grid_w: usize,
    /// Spots followed and decoded (each in both polarities).
    pub candidates: usize,
    /// Follow radius per frame, cells.
    pub follow_r: usize,
    /// Known polarity (session prior): only that one is decoded.
    pub polarity: Option<Polarity>,
}

impl Default for VideoConfig {
    fn default() -> Self {
        Self { grid_w: 80, candidates: 4, follow_r: 5, polarity: None }
    }
}

// ---------------------------------------------------------------- grid

/// Background level the discovery grid is normalised to.
const BG_REF: f32 = 60.0;

struct Grid {
    gw: usize,
    gh: usize,
    cell: usize,
    n: usize,
    /// Raw cell means, frame-major.
    raw: Vec<f32>,
    /// 3x3 spot means of the background-normalised grid (border spots 0).
    s3: Vec<f32>,
    /// Frame background: trimmed mean of the middle half of the cells.
    bg: Vec<f32>,
    /// Per-row trimmed mean (middle half of the row), frame-major.
    rows: Vec<f32>,
}

fn trimmed_mean(v: &mut [f32]) -> f32 {
    v.sort_by(|a, b| a.total_cmp(b));
    let lo = v.len() / 4;
    let hi = (v.len() - lo).max(lo + 1).min(v.len());
    v[lo..hi].iter().sum::<f32>() / (hi - lo).max(1) as f32
}

impl Grid {
    fn new(width: usize, height: usize, grid_w: usize) -> Self {
        let cell = width.div_ceil(grid_w.max(1)).max(1);
        let gw = (width / cell).max(1);
        let gh = (height / cell).max(1);
        Self { gw, gh, cell, n: 0, raw: vec![], s3: vec![], bg: vec![], rows: vec![] }
    }

    fn cells(&self) -> usize {
        self.gw * self.gh
    }

    /// Fold in one frame; a frame too small for the grid (`luma` shorter
    /// than the rows it covers, or `width` narrower) is skipped.
    fn push(&mut self, luma: &[u8], width: usize) {
        let (gw, gh, c) = (self.gw, self.gh, self.cell);
        if gw * c > width || luma.len() < gh * c * width {
            return;
        }
        let mut g = vec![0f32; gw * gh];
        for cy in 0..gh {
            for y in cy * c..(cy + 1) * c {
                let row = &luma[y * width..y * width + gw * c];
                for (cx, px) in row.chunks_exact(c).enumerate() {
                    g[cy * gw + cx] += px.iter().map(|&p| p as u32).sum::<u32>() as f32;
                }
            }
        }
        let k = 1.0 / (c * c) as f32;
        g.iter_mut().for_each(|v| *v *= k);
        let bg = trimmed_mean(&mut g.clone()).max(4.0); // a black frame would divide by ~0
        for cy in 0..gh {
            self.rows.push(trimmed_mean(&mut g[cy * gw..(cy + 1) * gw].to_vec()));
        }
        let kn = BG_REF / bg / 9.0;
        let mut s3 = vec![0f32; gw * gh];
        for y in 1..gh.saturating_sub(1) {
            for x in 1..gw - 1 {
                let j = y * gw + x;
                let s = g[j - gw - 1] + g[j - gw] + g[j - gw + 1] + g[j - 1] + g[j] + g[j + 1] + g[j + gw - 1] + g[j + gw] + g[j + gw + 1];
                s3[j] = s * kn;
            }
        }
        self.raw.extend_from_slice(&g);
        self.s3.extend_from_slice(&s3);
        self.bg.push(bg);
        self.n += 1;
    }

    fn s3_at(&self, t: usize, j: usize) -> f32 {
        self.s3[t * self.cells() + j]
    }

    /// Raw 3x3 spot mean at cell `j` of frame `t`.
    fn raw3(&self, t: usize, j: usize) -> f32 {
        let gw = self.gw;
        let f = &self.raw[t * self.cells()..(t + 1) * self.cells()];
        let (x, y) = (j % gw, j / gw);
        let mut s = 0.0;
        let mut m = 0;
        for yy in y.saturating_sub(1)..(y + 2).min(self.gh) {
            for xx in x.saturating_sub(1)..(x + 2).min(gw) {
                s += f[yy * gw + xx];
                m += 1;
            }
        }
        s / m as f32
    }

    /// Mean row level over the spot's rows at frame `t`.
    fn rows3(&self, t: usize, j: usize) -> f32 {
        let y = j / self.gw;
        let r = &self.rows[t * self.gh..(t + 1) * self.gh];
        let (a, b) = (y.saturating_sub(1), (y + 2).min(self.gh));
        r[a..b].iter().sum::<f32>() / (b - a) as f32
    }
}

// ---------------------------------------------------------------- envelope test

/// Keying-envelope test of one sequence. Returns (low, high) levels when it
/// passes; `min_switches` scales with the window.
fn envelope_levels(xs: &[f32], min_switches: usize) -> Option<(f32, f32)> {
    let n = xs.len();
    if n < 10 {
        return None;
    }
    let (mn, mx) = xs.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(a, b), &v| (a.min(v), b.max(v)));
    if mx - mn < 3.0 {
        return None;
    }
    let (mut m, mut lo, mut hi, mut nl) = (0.5 * (mn + mx), mn, mx, 0usize);
    for _ in 0..6 {
        let (mut sl, mut sh) = (0.0f32, 0.0f32);
        nl = 0;
        for &v in xs {
            if v < m {
                sl += v;
                nl += 1;
            } else {
                sh += v;
            }
        }
        if nl == 0 || nl == n {
            return None;
        }
        lo = sl / nl as f32;
        hi = sh / (n - nl) as f32;
        m = 0.5 * (lo + hi);
    }
    let span = hi - lo;
    if span < 3.0 || (nl as f32) < 0.08 * n as f32 || ((n - nl) as f32) < 0.08 * n as f32 {
        return None;
    }
    // switches with hysteresis at 1/4 and 3/4 of the span; run lengths per level
    let (mut near, mut sw, mut on, mut last) = (0usize, 0usize, xs[0] > m, None::<usize>);
    let (mut hi_runs, mut lo_runs) = (Vec::new(), Vec::new());
    for (i, &v) in xs.iter().enumerate() {
        if v - lo < 0.25 * span || hi - v < 0.25 * span {
            near += 1;
        }
        let flip = if on { v < lo + 0.25 * span } else { v > hi - 0.25 * span };
        if flip {
            if let Some(l) = last {
                if on {
                    hi_runs.push(i - l)
                } else {
                    lo_runs.push(i - l)
                }
            }
            on = !on;
            sw += 1;
            last = Some(i);
        }
    }
    if sw < min_switches || (near as f32) < 0.75 * n as f32 {
        return None;
    }
    // both levels must show runs of more than one length (not one period)
    let varied = |r: &[usize]| -> bool {
        let (a, b) = r.iter().fold((usize::MAX, 0), |(a, b), &x| (a.min(x), b.max(x)));
        r.len() >= 2 && b as f32 >= 2.0 * a as f32
    };
    (varied(&hi_runs) && varied(&lo_runs)).then_some((lo, hi))
}

#[derive(Debug, Clone, Copy)]
struct Seed {
    j: usize,
    /// First frame of the window it was found in.
    t0: usize,
    t1: usize,
    lo: f32,
    hi: f32,
    score: f32,
}

/// Best keyed spots of every window (2 s and 6 s, half overlap).
fn find_seeds(g: &Grid, fps: f32) -> Vec<Seed> {
    let (gw, gh) = (g.gw, g.gh);
    let mut seeds = Vec::new();
    let mut xs = Vec::new();
    for (win_s, min_sw) in [(6.0f32, 8usize), (2.0, 6)] {
        let len = ((win_s * fps) as usize).clamp(10, g.n.max(10));
        let hop = (len / 2).max(1);
        let mut t0 = 0;
        loop {
            let t1 = (t0 + len).min(g.n);
            if t1 - t0 < 10.min(g.n) || t1 <= t0 {
                break;
            }
            let mut found: Vec<Seed> = Vec::new();
            for y in 1..gh.saturating_sub(1) {
                for x in 1..gw.saturating_sub(1) {
                    let j = y * gw + x;
                    xs.clear();
                    xs.extend((t0..t1).map(|t| g.s3_at(t, j)));
                    if let Some((lo, hi)) = envelope_levels(&xs, min_sw) {
                        found.push(Seed { j, t0, t1, lo, hi, score: hi - lo });
                    }
                }
            }
            // local maxima only, at most 3 per window
            found.sort_by(|a, b| b.score.total_cmp(&a.score));
            let mut kept: Vec<Seed> = Vec::new();
            for s in found {
                let (x, y) = ((s.j % gw) as i64, (s.j / gw) as i64);
                if kept.iter().all(|k| ((k.j % gw) as i64 - x).abs() > 4 || ((k.j / gw) as i64 - y).abs() > 4) {
                    kept.push(s);
                    if kept.len() == 3 {
                        break;
                    }
                }
            }
            seeds.extend(kept);
            if t1 == g.n {
                break;
            }
            t0 += hop;
        }
    }
    seeds.sort_by(|a, b| b.score.total_cmp(&a.score));
    seeds
}

// ---------------------------------------------------------------- following

/// Move to the light within `r` cells: the cell that differs most from frame
/// `t_ref` (ties to the nearer cell), if that change is about half the span
/// or more and clearly more than at the current spot; then the centre of the
/// connected cells that changed nearly as much (the middle of the light).
fn follow(g: &Grid, j: usize, t: usize, t_ref: usize, span: f32, r: usize) -> usize {
    let (gw, gh) = (g.gw as i64, g.gh as i64);
    let (cx, cy) = ((j % g.gw) as i64, (j / g.gw) as i64);
    let d = |q: usize| (g.s3_at(t, q) - g.s3_at(t_ref, q)).abs();
    let here = d(j);
    let r = r as i64;
    let (xa, xb, ya, yb) = ((cx - r).max(1), (cx + r).min(gw - 2), (cy - r).max(1), (cy + r).min(gh - 2));
    let (mut best, mut bq, mut bscore) = (here, j, here);
    for y in ya..=yb {
        for x in xa..=xb {
            let q = (y * gw + x) as usize;
            let v = d(q);
            let score = v - 0.01 * span * (((x - cx).pow(2) + (y - cy).pow(2)) as f32).sqrt();
            if score > bscore {
                (best, bq, bscore) = (v, q, score);
            }
        }
    }
    if !(best >= 0.45 * span && best - here >= 0.2 * span && here < 0.85 * best) {
        return j;
    }
    // centre of the cells connected to the best one that changed nearly as much
    let w = (xb - xa + 1) as usize;
    let idx = |q: usize| ((q / g.gw) as i64 - ya) as usize * w + ((q % g.gw) as i64 - xa) as usize;
    let mut seen = vec![false; w * (yb - ya + 1) as usize];
    let mut stack = vec![bq];
    seen[idx(bq)] = true;
    let (mut sx, mut sy, mut sn) = (0.0f64, 0.0f64, 0.0f64);
    while let Some(q) = stack.pop() {
        let (x, y) = ((q % g.gw) as i64, (q / g.gw) as i64);
        sx += x as f64;
        sy += y as f64;
        sn += 1.0;
        for (dx, dy) in [(-1i64, 0i64), (1, 0), (0, -1), (0, 1)] {
            let (nx, ny) = (x + dx, y + dy);
            if nx < xa || nx > xb || ny < ya || ny > yb {
                continue;
            }
            let nq = (ny * gw + nx) as usize;
            if !seen[idx(nq)] && d(nq) >= 0.7 * best {
                seen[idx(nq)] = true;
                stack.push(nq);
            }
        }
    }
    let (x, y) = ((sx / sn).round() as usize, (sy / sn).round() as usize);
    y * g.gw + x
}

/// Spot cell of every frame, followed forward and backward from the seed.
/// The search radius grows while the light stays at its low level (it may
/// move unseen through a word gap): `r` plus 10 % of the grid width per
/// second, up to a third of the grid.
fn track(g: &Grid, s: &Seed, r: usize, fps: f32) -> Vec<usize> {
    let span = s.hi - s.lo;
    let low = |t: usize, j: usize| g.s3_at(t, j) - s.lo < 0.3 * span;
    let grow = 0.1 * g.gw as f32 / fps;
    let r_max = (g.gw.max(g.gh) / 3).max(r);
    let radius = |since: usize| (r + (since as f32 * grow).round() as usize).min(r_max);
    let mut path = vec![s.j; g.n];
    let start = s.t0;
    for dir in [1i64, -1] {
        let (mut j, mut tref, mut since) = (s.j, None::<usize>, 0usize);
        let frames: Box<dyn Iterator<Item = usize>> = if dir > 0 { Box::new(start..g.n) } else { Box::new((0..start).rev()) };
        for t in frames {
            if t != start {
                let nb = if dir > 0 { t - 1 } else { t + 1 };
                j = follow(g, j, t, tref.unwrap_or(nb), span, radius(since));
            }
            path[t] = j;
            if low(t, j) {
                tref = Some(t);
                since += 1;
            } else {
                since = 0;
            }
        }
    }
    path
}

// ---------------------------------------------------------------- trace

struct Trace {
    /// Key-down level 0..1 per frame, bright polarity.
    x: Vec<f32>,
    span: f32,
    noise: f32,
}

/// Least squares `v = a + b1 u1 + b2 u2` (ridge on b), returns (a, b1, b2).
fn fit2(v: &[f32], u1: &[f32], u2: &[f32], idx: &[usize]) -> (f64, f64, f64) {
    let n = idx.len() as f64;
    let mean = |a: &[f32]| idx.iter().map(|&i| a[i] as f64).sum::<f64>() / n;
    let (mv, m1, m2) = (mean(v), mean(u1), mean(u2));
    if idx.len() < 8 {
        return (mv, 0.0, 0.0);
    }
    let (mut s11, mut s22, mut s12, mut s1v, mut s2v) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for &i in idx {
        let (a, b, c) = (u1[i] as f64 - m1, u2[i] as f64 - m2, v[i] as f64 - mv);
        s11 += a * a;
        s22 += b * b;
        s12 += a * b;
        s1v += a * c;
        s2v += b * c;
    }
    let lam = 1e-3 * (s11 + s22) + 1e-6 * n;
    let (a11, a22) = (s11 + lam, s22 + lam);
    let det = a11 * a22 - s12 * s12;
    if det.abs() < 1e-12 {
        return (mv, 0.0, 0.0);
    }
    let b1 = (s1v * a22 - s2v * s12) / det;
    let b2 = (s2v * a11 - s1v * s12) / det;
    (mv - b1 * m1 - b2 * m2, b1, b2)
}

/// Detrended envelope of the followed spot.
fn trace(g: &Grid, path: &[usize]) -> Option<Trace> {
    let n = g.n;
    let v: Vec<f32> = (0..n).map(|t| g.raw3(t, path[t])).collect();
    let u1: Vec<f32> = g.bg.clone();
    // the spot's rows relative to the frame background: rolling-shutter bands
    let u2: Vec<f32> = (0..n).map(|t| g.rows3(t, path[t]) - g.bg[t]).collect();
    // initial states from the normalised grid (exposure already divided out)
    let norm: Vec<f32> = (0..n).map(|t| g.s3_at(t, path[t])).collect();
    let (mn, mx) = norm.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(a, b), &x| (a.min(x), b.max(x)));
    if mx - mn <= 1e-3 || mx.is_nan() {
        return None;
    }
    let mut thr = 0.5 * (mn + mx);
    for _ in 0..8 {
        let (lo, hi): (Vec<f32>, Vec<f32>) = norm.iter().partition(|&&x| x < thr);
        if lo.is_empty() || hi.is_empty() {
            return None;
        }
        thr = 0.5 * (lo.iter().sum::<f32>() / lo.len() as f32 + hi.iter().sum::<f32>() / hi.len() as f32);
    }
    let mut on: Vec<bool> = norm.iter().map(|&x| x >= thr).collect();
    let mut x = vec![0f32; n];
    let (mut span, mut noise) = (0f32, 0f32);
    for _ in 0..4 {
        let clear = |s: bool| -> Vec<usize> { (0..n).filter(|&t| on[t] == s && (t == 0 || on[t - 1] == s) && (t + 1 == n || on[t + 1] == s)).collect() };
        let (i0, i1) = (clear(false), clear(true));
        if i0.len() < 3 || i1.len() < 3 {
            return None;
        }
        let (p0, p1) = (fit2(&v, &u1, &u2, &i0), fit2(&v, &u1, &u2, &i1));
        let pred = |p: (f64, f64, f64), t: usize| (p.0 + p.1 * u1[t] as f64 + p.2 * u2[t] as f64) as f32;
        let spans: Vec<f32> = (0..n).map(|t| pred(p1, t) - pred(p0, t)).collect();
        let mut sorted = spans.clone();
        sorted.sort_by(|a, b| a.total_cmp(b));
        let med_span = sorted[n / 2];
        if med_span.abs() < 1e-3 {
            return None;
        }
        span = med_span.abs();
        for t in 0..n {
            let s = if spans[t].abs() > 0.3 * span { spans[t] } else { med_span };
            x[t] = (v[t] - pred(p0, t)) / s;
        }
        // residual noise (robust: 30th percentile of distances to the own level)
        let mut res: Vec<f32> = i0.iter().map(|&t| (v[t] - pred(p0, t)).abs()).chain(i1.iter().map(|&t| (v[t] - pred(p1, t)).abs())).collect();
        res.sort_by(|a, b| a.total_cmp(b));
        noise = res[(0.3 * (res.len() - 1) as f32).round() as usize] / 0.385;
        on = x.iter().map(|&a| a >= 0.5).collect();
    }
    Some(Trace { x, span, noise })
}

/// Dead band at both ends, so frames at a level give an exact level.
fn squelch(a: f32) -> f32 {
    const DEAD: f32 = 0.15;
    ((a - DEAD) / (1.0 - 2.0 * DEAD)).clamp(0.0, 1.0)
}

/// Envelope at 1 kHz: frame values at frame centres, linear in between
/// (a partly exposed frame moves the edge by a fraction of a frame).
fn baseband(x: &[f32], fps: f32, invert: bool) -> Baseband {
    let rate = 1000.0f64;
    let fps = fps as f64;
    let dur = x.len() as f64 / fps;
    let m = (dur * rate).ceil() as usize;
    let val = |k: usize| {
        let a = squelch(x[k]);
        if invert {
            1.0 - a
        } else {
            a
        }
    };
    let values = (0..m)
        .map(|i| {
            let f = (i as f64 + 0.5) / rate * fps - 0.5; // in frame-centre units
            let a = if f <= 0.0 {
                val(0)
            } else if f >= (x.len() - 1) as f64 {
                val(x.len() - 1)
            } else {
                let k = f.floor() as usize;
                let w = (f - k as f64) as f32;
                val(k) * (1.0 - w) + val(k + 1) * w
            };
            Complex::new(a + 1e-4, 0.0)
        })
        .collect();
    Baseband { rate_hz: rate, start_s: 0.0, values }
}

/// Pearson correlation of two equally long sequences (0 if one is flat).
fn correlation(a: &[f32], b: &[f32]) -> f32 {
    let n = a.len().min(b.len()).max(1) as f64;
    let (ma, mb) = (a.iter().map(|&x| x as f64).sum::<f64>() / n, b.iter().map(|&x| x as f64).sum::<f64>() / n);
    let (mut sab, mut saa, mut sbb) = (0.0, 0.0, 0.0);
    for (&x, &y) in a.iter().zip(b) {
        let (x, y) = (x as f64 - ma, y as f64 - mb);
        sab += x * y;
        saa += x * x;
        sbb += y * y;
    }
    if saa <= 0.0 || sbb <= 0.0 {
        return 0.0;
    }
    (sab / (saa * sbb).sqrt()) as f32
}

/// Polarity evidence: share of interior key-down runs longer than 5 dits
/// (Morse marks are 1 or 3 units; read with the wrong polarity, every word
/// gap becomes a 7-unit mark), plus 0.05 when the clip starts and ends key
/// down (recordings usually start and end idle).
fn long_marks(x: &[f32], invert: bool, dit_frames: f32) -> f32 {
    let down = |a: f32| (a >= 0.5) != invert;
    let mut runs: Vec<(bool, usize)> = Vec::new();
    for &a in x {
        match runs.last_mut() {
            Some(r) if r.0 == down(a) => r.1 += 1,
            _ => runs.push((down(a), 1)),
        }
    }
    let edges = if runs.first().is_some_and(|r| r.0) && runs.last().is_some_and(|r| r.0) { 0.05 } else { 0.0 };
    if runs.len() < 3 {
        return edges;
    }
    let inner = &runs[1..runs.len() - 1];
    let marks: Vec<usize> = inner.iter().filter(|r| r.0).map(|r| r.1).collect();
    if marks.is_empty() {
        return edges;
    }
    edges + marks.iter().filter(|&&m| m as f32 > 5.0 * dit_frames).count() as f32 / marks.len() as f32
}

/// Lower is better: status first, then the timing misfit.
fn rank(r: &DecodeResult) -> f32 {
    let base = match r.status {
        Status::Ok => 0.0,
        Status::LowConfidence => 10.0,
        Status::NoSignal => 100.0,
    };
    base + r.timing_misfit.unwrap_or(5.0)
}

/// Light region at discovery: the cells around the seed whose mean change
/// between the seed's two states is at least half of the seed's.
fn roi_box(g: &Grid, s: &Seed) -> [usize; 4] {
    let (gw, gh) = (g.gw, g.gh);
    let mid = 0.5 * (s.lo + s.hi);
    let (mut on, mut off) = (Vec::new(), Vec::new());
    for t in s.t0..s.t1 {
        if g.s3_at(t, s.j) >= mid {
            on.push(t)
        } else {
            off.push(t)
        }
    }
    let cells = g.cells();
    let mean_at = |ts: &[usize], q: usize| ts.iter().map(|&t| g.raw[t * cells + q]).sum::<f32>() / ts.len().max(1) as f32;
    let diff = |q: usize| (mean_at(&on, q) - mean_at(&off, q)).abs();
    let d0 = diff(s.j).max(1e-3);
    // flood fill from the seed
    let mut inr = vec![false; cells];
    let mut stack = vec![s.j];
    inr[s.j] = true;
    let (mut x0, mut y0, mut x1, mut y1) = (s.j % gw, s.j / gw, s.j % gw, s.j / gw);
    while let Some(q) = stack.pop() {
        let (x, y) = (q % gw, q / gw);
        x0 = x0.min(x);
        y0 = y0.min(y);
        x1 = x1.max(x);
        y1 = y1.max(y);
        for (dx, dy) in [(-1i64, 0i64), (1, 0), (0, -1), (0, 1)] {
            let (nx, ny) = (x as i64 + dx, y as i64 + dy);
            if nx < 0 || ny < 0 || nx >= gw as i64 || ny >= gh as i64 {
                continue;
            }
            let nq = ny as usize * gw + nx as usize;
            if !inr[nq] && diff(nq) >= 0.5 * d0 {
                inr[nq] = true;
                stack.push(nq);
            }
        }
    }
    let c = g.cell;
    [x0 * c, y0 * c, (x1 - x0 + 1) * c, (y1 - y0 + 1) * c]
}

// ---------------------------------------------------------------- decode

/// Decode luma frames (`width * height` bytes each) at `fps`.
pub fn decode_frames<'a, I>(frames: I, width: usize, height: usize, fps: f32, cfg: &DecoderConfig, vcfg: &VideoConfig) -> VideoDecode
where
    I: IntoIterator<Item = &'a [u8]>,
{
    let mut g = Grid::new(width, height, vcfg.grid_w);
    if width == 0 || height == 0 || width > MAX_VIDEO_DIM || height > MAX_VIDEO_DIM {
        return decode_grid(g, width, height, fps, cfg, vcfg);
    }
    for f in frames {
        g.push(f, width);
    }
    decode_grid(g, width, height, fps, cfg, vcfg)
}

/// One decoded candidate: spot, followed path and polarity.
struct Cand {
    q: f32,
    r: DecodeResult,
    seed: Seed,
    path: std::rc::Rc<Vec<usize>>,
    pol: Polarity,
    snr: f32,
}

fn decode_grid(g: Grid, width: usize, height: usize, fps: f32, cfg: &DecoderConfig, vcfg: &VideoConfig) -> VideoDecode {
    let mut meta = VideoMeta {
        width,
        height,
        fps,
        frames: g.n,
        roi: None,
        moved_px: 0.0,
        polarity: None,
        max_wpm: max_wpm(fps),
        frames_per_dit: None,
        speed_exceeds_frame_rate: false,
        video_snr_db: None,
        candidates: 0,
    };
    if g.n < 10 || g.gw < 3 || g.gh < 3 {
        return VideoDecode { result: DecodeResult::no_signal(None), video: meta };
    }
    let seeds = find_seeds(&g, fps);
    let mut all: Vec<Cand> = Vec::new();
    let mut tried: Vec<Vec<f32>> = Vec::new();
    for s in seeds.iter() {
        if meta.candidates >= vcfg.candidates.max(1) {
            break;
        }
        let path = std::rc::Rc::new(track(&g, s, vcfg.follow_r, fps));
        // the same light seen from another spot or window: skip
        let norm: Vec<f32> = (0..g.n).map(|t| g.s3_at(t, path[t])).collect();
        if tried.iter().any(|p| correlation(p, &norm) > 0.95) {
            continue;
        }
        tried.push(norm);
        meta.candidates += 1;
        let Some(tr) = trace(&g, &path) else {
            continue;
        };
        let snr = 20.0 * (tr.span / tr.noise.max(1e-3)).log10();
        for pol in [Polarity::Bright, Polarity::Dark].into_iter().filter(|p| vcfg.polarity.is_none_or(|q| q == *p)) {
            let bb = baseband(&tr.x, fps, pol == Polarity::Dark);
            let car = Carrier { freq_hz: 0.0, peak_db: snr, threshold_db: 0.0 };
            // the M12 net is trained on radio audio, not brightness traces
            let r = decode_carrier(&bb, car, &DecoderConfig { neural: false, ..*cfg });
            let dit_frames = r.wpm.map_or(f32::INFINITY, |w| fps * 1.2 / w);
            let q = rank(&r) + long_marks(&tr.x, pol == Polarity::Dark, dit_frames);
            all.push(Cand { q, r, seed: *s, path: path.clone(), pol, snr });
        }
    }
    // a light lost for part of the clip decodes part of the text with as
    // good a timing fit: prefer the candidates that read more characters
    let groups = |r: &DecodeResult| r.raw.iter().filter(|g| g.trim() != "").count() as f32;
    let most = all.iter().map(|c| groups(&c.r)).fold(1.0f32, f32::max);
    let best = all.into_iter().min_by(|a, b| {
        let qa = a.q + 0.1 * (1.0 - groups(&a.r) / most);
        let qb = b.q + 0.1 * (1.0 - groups(&b.r) / most);
        qa.total_cmp(&qb)
    });
    let Some(Cand { mut r, seed: s, path, pol, snr, .. }) = best else {
        return VideoDecode { result: DecodeResult::no_signal(None), video: meta };
    };
    r.carrier_hz = None;
    r.snr_db = Some(snr);
    meta.polarity = Some(pol);
    meta.video_snr_db = Some(snr);
    meta.roi = Some(roi_box(&g, &s));
    let c = g.cell as f32;
    let (x0, y0) = ((s.j % g.gw) as f32, (s.j / g.gw) as f32);
    meta.moved_px = path.iter().map(|&q| (((q % g.gw) as f32 - x0).powi(2) + ((q / g.gw) as f32 - y0).powi(2)).sqrt() * c).fold(0.0, f32::max);
    if let Some(w) = r.wpm {
        let fpd = fps * 1.2 / w;
        meta.frames_per_dit = Some(fpd);
        meta.speed_exceeds_frame_rate = fpd < MIN_FRAMES_PER_DIT;
    }
    VideoDecode { result: r, video: meta }
}

/// Decode a Y4M stream.
pub fn decode_y4m<R: Read>(r: R, cfg: &DecoderConfig, vcfg: &VideoConfig) -> Result<VideoDecode, DecodeError> {
    let mut rd = Y4mReader::new(r)?;
    let (w, h, fps) = (rd.header.width, rd.header.height, rd.header.fps());
    let mut g = Grid::new(w, h, vcfg.grid_w);
    while let Some(f) = rd.next_luma()? {
        g.push(f, w);
    }
    Ok(decode_grid(g, w, h, fps, cfg, vcfg))
}

/// Decode a `.y4m` file.
pub fn decode_y4m_file(path: &Path, cfg: &DecoderConfig) -> Result<VideoDecode, DecodeError> {
    decode_y4m(std::fs::File::open(path)?, cfg, &VideoConfig::default())
}

/// True for file names the video front end reads directly.
pub fn is_y4m(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("y4m"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_parses_rate_and_colourspace() {
        let h = parse_y4m_header("YUV4MPEG2 W160 H120 F30000:1001 Ip A1:1 C420jpeg XYSCSS=420JPEG").unwrap();
        assert_eq!((h.width, h.height, h.fps_num, h.fps_den), (160, 120, 30000, 1001));
        assert!((h.fps() - 29.97).abs() < 0.01);
        assert_eq!(h.extra_plane_bytes().unwrap(), 2 * 80 * 60);
        let m = parse_y4m_header("YUV4MPEG2 W5 H3 F15:1 Cmono").unwrap();
        assert_eq!(m.extra_plane_bytes().unwrap(), 0);
        // default colour space: 4:2:0, odd sizes round up
        assert_eq!(parse_y4m_header("YUV4MPEG2 W5 H3 F15:1").unwrap().extra_plane_bytes().unwrap(), 2 * 3 * 2);
        assert!(parse_y4m_header("YUV4MPEG2 W5 H3 F15:1 C420p10").is_err());
        assert!(parse_y4m_header("YUV4MPEG2 W5 F15:1").is_err());
        assert!(parse_y4m_header("YUV4MPEG2 W5 H3 F0:1").is_err());
        assert!(parse_y4m_header("YUV4MPEG W5 H3 F1:1").is_err());
    }

    #[test]
    fn reader_skips_chroma_and_frame_params() {
        let mut b = b"YUV4MPEG2 W4 H2 F10:1 C420\n".to_vec();
        for k in 0..3u8 {
            b.extend_from_slice(if k == 1 { b"FRAME Ixyz\n" } else { b"FRAME\n" });
            b.extend_from_slice(&[k; 8]);
            b.extend_from_slice(&[200; 4]); // two 2x1 chroma planes
        }
        let mut r = Y4mReader::new(&b[..]).unwrap();
        for k in 0..3u8 {
            assert_eq!(r.next_luma().unwrap().unwrap(), &[k; 8]);
        }
        assert!(r.next_luma().unwrap().is_none());
        b.truncate(b.len() - 3);
        let mut r = Y4mReader::new(&b[..]).unwrap();
        r.next_luma().unwrap();
        r.next_luma().unwrap();
        assert!(r.next_luma().is_err());
    }

    #[test]
    fn envelope_test_rejects_periodic_and_steady() {
        // periodic square wave: one run length per level
        let sq: Vec<f32> = (0..300).map(|i| if (i / 5) % 2 == 0 { 10.0 } else { 60.0 }).collect();
        assert!(envelope_levels(&sq, 6).is_none());
        // uneven duty still periodic
        let duty: Vec<f32> = (0..300).map(|i| if i % 12 < 3 { 60.0 } else { 10.0 }).collect();
        assert!(envelope_levels(&duty, 6).is_none());
        let steady = vec![200.0; 300];
        assert!(envelope_levels(&steady, 6).is_none());
        // sine (flicker beat): levels in between
        let sine: Vec<f32> = (0..300).map(|i| 40.0 + 20.0 * (i as f32 * 0.7).sin()).collect();
        assert!(envelope_levels(&sine, 6).is_none());
        // Morse-like runs: 1 and 3 on, 1, 3 and 7 off
        let pat = [(1, 2), (0, 2), (1, 6), (0, 6), (1, 2), (0, 14), (1, 6), (0, 2), (1, 2), (0, 6)];
        let mut m = Vec::new();
        while m.len() < 300 {
            for &(on, k) in &pat {
                m.extend(std::iter::repeat_n(if on == 1 { 60.0 } else { 10.0 }, k));
            }
        }
        let (lo, hi) = envelope_levels(&m, 6).unwrap();
        assert!((lo - 10.0).abs() < 0.1 && (hi - 60.0).abs() < 0.1);
    }

    #[test]
    fn max_wpm_formula() {
        assert!((max_wpm(30.0) - 18.0).abs() < 1e-6);
        assert!((max_wpm(60.0) - 36.0).abs() < 1e-6);
    }
}
