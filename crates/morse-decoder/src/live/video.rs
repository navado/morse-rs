//! Video input of the live session: frames are box-averaged to a grey grid
//! and kept for the window until the light is found; from then on only the
//! light's brightness trace is kept, and its synthesised tone feeds the
//! session's second stream decoder.

use std::collections::VecDeque;

use super::buffers::{Levels, ToneSynth};

/// Input frame size and its grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Shape {
    pub w: usize,
    pub h: usize,
    pub cell: usize,
    pub gw: usize,
    pub gh: usize,
}

impl Shape {
    pub fn new(w: usize, h: usize, grid_w: usize) -> Self {
        let cell = w.div_ceil(grid_w.max(1)).max(1);
        Self { w, h, cell, gw: (w / cell).max(1), gh: (h / cell).max(1) }
    }

    /// Box average of `luma` (`w * h` bytes) to the grid.
    pub fn grid(&self, luma: &[u8]) -> Vec<u8> {
        let (gw, gh, c) = (self.gw, self.gh, self.cell);
        let mut acc = vec![0u32; gw * gh];
        for y in 0..gh * c {
            let row = &luma[y * self.w..y * self.w + gw * c];
            let a = &mut acc[(y / c) * gw..(y / c + 1) * gw];
            for (cx, px) in row.chunks_exact(c).enumerate() {
                a[cx] += px.iter().map(|&p| p as u32).sum::<u32>();
            }
        }
        let k = (c * c) as u32;
        acc.into_iter().map(|v| ((v + k / 2) / k) as u8).collect()
    }

    /// Mean of the grid cells in `roi` (x, y, w, h in cells).
    pub fn roi_mean(&self, g: &[u8], roi: [usize; 4]) -> f32 {
        let [x, y, w, h] = roi;
        let (x1, y1) = ((x + w).min(self.gw), (y + h).min(self.gh));
        let mut s = 0u32;
        let mut n = 0u32;
        for yy in y.min(y1)..y1 {
            for xx in x.min(x1)..x1 {
                s += g[yy * self.gw + xx] as u32;
                n += 1;
            }
        }
        s as f32 / n.max(1) as f32
    }
}

/// The light, once found.
pub(crate) struct Roi {
    /// Grid cells: x, y, w, h.
    pub roi: [usize; 4],
    pub dark: bool,
    /// Frame time and raw brightness, for the window.
    pub trace: VecDeque<(f64, f32)>,
    pub levels: Option<Levels>,
    pub levels_t: f64,
    pub synth: ToneSynth,
    /// Last frame at which the levels showed keying.
    pub keyed_t: f64,
    /// The polarity was confirmed on the trace (or flipped once).
    pub pol_settled: bool,
    pub pol_checked_t: f64,
}

pub(crate) enum Mode {
    /// Searching: grid frames of the window.
    Grid(VecDeque<(f64, Vec<u8>)>),
    Roi(Box<Roi>),
}

pub(crate) struct VideoIn {
    pub shape: Shape,
    pub mode: Mode,
    pub last_t: Option<f64>,
    dts: VecDeque<f64>,
    pub next_discover: f64,
    /// Light of the last search (grid cells, dark), waiting for a second
    /// search that agrees: a short window can read the light in the wrong
    /// polarity (word gaps as marks).
    pub candidate: Option<([usize; 4], bool)>,
}

impl VideoIn {
    pub fn new(shape: Shape) -> Self {
        Self { shape, mode: Mode::Grid(VecDeque::new()), last_t: None, dts: VecDeque::new(), next_discover: f64::NEG_INFINITY, candidate: None }
    }

    pub fn note_frame(&mut self, t: f64) {
        if let Some(l) = self.last_t {
            self.dts.push_back(t - l);
            if self.dts.len() > 120 {
                self.dts.pop_front();
            }
        }
        self.last_t = Some(t);
    }

    /// Median frame rate of the recent frames.
    pub fn fps(&self) -> f32 {
        if self.dts.is_empty() {
            return 30.0;
        }
        let mut d: Vec<f64> = self.dts.iter().copied().collect();
        d.sort_by(|a, b| a.total_cmp(b));
        (1.0 / d[d.len() / 2].max(1e-3)) as f32
    }
}

/// Two searches found the same light: the centre of each box lies in the
/// other, same polarity.
pub(crate) fn same_light(a: ([usize; 4], bool), b: ([usize; 4], bool)) -> bool {
    let inside = |r: [usize; 4], q: [usize; 4]| {
        let (cx, cy) = (2 * q[0] + q[2], 2 * q[1] + q[3]);
        (2 * r[0]..=2 * (r[0] + r[2])).contains(&cx) && (2 * r[1]..=2 * (r[1] + r[3])).contains(&cy)
    };
    a.1 == b.1 && inside(a.0, b.0) && inside(b.0, a.0)
}

/// Key-down runs longer than 5 dits inside the trace, per polarity
/// (bright, dark). Morse marks are 1 or 3 dits; read with the wrong
/// polarity, every word gap (7 dits) becomes a mark. The dit is the
/// 25th percentile of all run lengths (dits and element gaps are the
/// most common runs in either polarity). `None` without levels or runs.
pub(crate) fn long_marks(trace: &VecDeque<(f64, f32)>, lv: &Levels) -> Option<(usize, usize)> {
    let mut runs: Vec<(bool, usize)> = Vec::new();
    for &(_, b) in trace {
        let on = lv.amp(b, false) >= 0.5;
        match runs.last_mut() {
            Some(r) if r.0 == on => r.1 += 1,
            _ => runs.push((on, 1)),
        }
    }
    if runs.len() < 8 {
        return None;
    }
    let inner = &runs[1..runs.len() - 1];
    let mut lens: Vec<usize> = inner.iter().map(|r| r.1).collect();
    lens.sort_unstable();
    let dit = lens[lens.len() / 4].max(1) as f32;
    let count = |on: bool| inner.iter().filter(|r| r.0 == on && r.1 as f32 > 5.0 * dit).count();
    Some((count(true), count(false)))
}

/// Brightness trace to tone: levels over the whole trace, synthesised from
/// its first frame. Returns the samples and the shared time of the first.
pub(crate) fn trace_tone(trace: &VecDeque<(f64, f32)>, dark: bool, sr: u32, tone_hz: f32, max_fill_s: f64) -> Option<(Vec<f32>, f64)> {
    let bs: Vec<f32> = trace.iter().map(|p| p.1).collect();
    let lv = Levels::of(&bs).filter(|l| l.keyed())?;
    let t0 = trace.front()?.0;
    let mut s = ToneSynth::new(t0, sr, tone_hz, max_fill_s);
    let mut x = Vec::new();
    for &(t, b) in trace {
        x.extend(s.push(t, lv.amp(b, dark)).0);
    }
    Some((x, t0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_averages_cells() {
        let s = Shape::new(160, 120, 80);
        assert_eq!((s.cell, s.gw, s.gh), (2, 80, 60));
        let mut f = vec![10u8; 160 * 120];
        for y in 50..70 {
            for x in 70..90 {
                f[y * 160 + x] = 230;
            }
        }
        let g = s.grid(&f);
        assert_eq!(g.len(), 80 * 60);
        assert_eq!(g[30 * 80 + 40], 230);
        assert_eq!(g[0], 10);
        assert_eq!(s.roi_mean(&g, [35, 25, 10, 10]), 230.0);
    }
}
