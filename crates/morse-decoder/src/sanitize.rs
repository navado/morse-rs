//! Input hygiene: non-finite samples and single huge outliers.
//!
//! A NaN or infinite sample poisons every sum it enters (the long-term
//! spectrum, the mixer, the envelope), and one sample a million times the
//! signal flattens the long-term spectrum so no carrier stands out. Every
//! entry point therefore replaces non-finite samples by 0, and the tone
//! path clips samples far above a running level.
//!
//! The level is causal, so batch and stream clip alike and chunking does
//! not matter: per block of 10 ms the median of |x| (a sinusoid of
//! amplitude A gives 0.71 A, Gaussian noise 0.67 sigma; one spike does not
//! move it), held as a running maximum that falls by 20 dB in 30 s. A
//! sample beyond `CLIP_RATIO` times the level of the blocks before it is
//! clipped to that. Static crashes and keying stay far below this (a
//! crash peaks a few times the tone), and a level of 0 (digital silence
//! so far) clips nothing. The tap front end gets unclipped samples: key
//! clicks are short transients by design.

use std::borrow::Cow;

/// Clip at this multiple of the running level (24 dB).
pub const CLIP_RATIO: f32 = 16.0;

/// Replace NaN and infinite samples by 0; borrows when there are none.
pub fn finite_samples(x: &[f32]) -> Cow<'_, [f32]> {
    if x.iter().all(|v| v.is_finite()) {
        Cow::Borrowed(x)
    } else {
        Cow::Owned(x.iter().map(|&v| if v.is_finite() { v } else { 0.0 }).collect())
    }
}

/// Causal outlier clipper (see the module docs); also zeroes non-finite
/// samples.
#[derive(Debug, Clone)]
pub struct Clipper {
    block: usize,
    decay: f32,
    level: f32,
    buf: Vec<f32>,
}

impl Clipper {
    pub fn new(sr: u32) -> Self {
        let block = ((sr as usize) / 100).max(16);
        let blocks_per_s = sr.max(1) as f32 / block as f32;
        Self { block, decay: 0.1f32.powf(1.0 / (30.0 * blocks_per_s)), level: 0.0, buf: Vec::with_capacity(block) }
    }

    /// Running level (0 before the first block with signal).
    pub fn level(&self) -> f32 {
        self.level
    }

    fn one(&mut self, v: f32) -> f32 {
        let v = if v.is_finite() { v } else { 0.0 };
        self.buf.push(v.abs());
        if self.buf.len() == self.block {
            let m = self.buf.len() / 2;
            let med = *self.buf.select_nth_unstable_by(m, |a, b| a.total_cmp(b)).1;
            self.level = med.max(self.level * self.decay);
            self.buf.clear();
        }
        let lim = CLIP_RATIO * self.level;
        if self.level > 0.0 && v.abs() > lim {
            lim.copysign(v)
        } else {
            v
        }
    }

    /// Clip `x` in place.
    pub fn process(&mut self, x: &mut [f32]) {
        for v in x.iter_mut() {
            *v = self.one(*v);
        }
    }

    /// `x` clipped; borrows when nothing changes.
    pub fn apply<'a>(&mut self, x: &'a [f32]) -> Cow<'a, [f32]> {
        let mut out: Option<Vec<f32>> = None;
        for (i, &v) in x.iter().enumerate() {
            let c = self.one(v);
            if let Some(o) = out.as_mut() {
                o.push(c);
            } else if c.to_bits() != v.to_bits() {
                let mut o = Vec::with_capacity(x.len());
                o.extend_from_slice(&x[..i]);
                o.push(c);
                out = Some(o);
            }
        }
        out.map_or(Cow::Borrowed(x), Cow::Owned)
    }
}

/// Batch form of `Clipper`: non-finite samples zeroed and outliers
/// clipped, as a stream would.
pub fn clip_outliers(x: &[f32], sr: u32) -> Cow<'_, [f32]> {
    Clipper::new(sr).apply(x)
}

/// `pcm` ready for the tone path: non-finite samples zeroed, outliers
/// clipped (borrowed when nothing changes).
pub(crate) fn tone_pcm(pcm: &crate::types::Pcm) -> Cow<'_, crate::types::Pcm> {
    match clip_outliers(&pcm.samples, pcm.sr) {
        Cow::Borrowed(_) => Cow::Borrowed(pcm),
        Cow::Owned(samples) => Cow::Owned(crate::types::Pcm { sr: pcm.sr, samples }),
    }
}

/// `pcm` with non-finite samples zeroed (borrowed when there are none).
pub(crate) fn finite_pcm(pcm: &crate::types::Pcm) -> Cow<'_, crate::types::Pcm> {
    match finite_samples(&pcm.samples) {
        Cow::Borrowed(_) => Cow::Borrowed(pcm),
        Cow::Owned(samples) => Cow::Owned(crate::types::Pcm { sr: pcm.sr, samples }),
    }
}
