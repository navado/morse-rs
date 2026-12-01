use std::path::Path;

use crate::types::{DecodeError, Pcm};

/// Read a WAV file (integer or float samples, any channel count), mixed to
/// mono (`downmix`). Sample rates outside `MIN_SAMPLE_RATE..=MAX_SAMPLE_RATE`
/// are an `Unsupported` error.
pub fn read_wav(path: &Path) -> Result<Pcm, DecodeError> {
    let mut r = hound::WavReader::open(path)?;
    let spec = r.spec();
    crate::types::check_sample_rate(spec.sample_rate).map_err(DecodeError::Unsupported)?;
    let ch = spec.channels.max(1) as usize;
    let interleaved: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => r.samples::<f32>().collect::<Result<_, _>>()?,
        hound::SampleFormat::Int => {
            let scale = 1.0 / ((1i64 << (spec.bits_per_sample - 1)) - 1) as f32;
            r.samples::<i32>().map(|s| s.map(|v| v as f32 * scale)).collect::<Result<_, _>>()?
        }
    };
    Ok(Pcm { sr: spec.sample_rate, samples: downmix(&interleaved, ch) })
}

/// Mono mix of interleaved frames. When the mix holds far less energy than
/// the channels (anti-phase stereo, where the average cancels), the
/// strongest channel is used instead.
pub fn downmix(interleaved: &[f32], channels: usize) -> Vec<f32> {
    let ch = channels.max(1);
    let fin = |v: f32| if v.is_finite() { v as f64 } else { 0.0 };
    let mix: Vec<f32> = interleaved.chunks(ch).map(|f| f.iter().sum::<f32>() / ch as f32).collect();
    if ch == 1 {
        return mix;
    }
    let mut energy = vec![0.0f64; ch];
    for f in interleaved.chunks(ch) {
        for (e, &v) in energy.iter_mut().zip(f) {
            *e += fin(v) * fin(v);
        }
    }
    let mixed: f64 = mix.iter().map(|&v| fin(v) * fin(v)).sum();
    let (best, &top) = energy.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).expect("channels");
    // equal in-phase channels: mix = each channel; anti-phase: mix ~ 0.
    // 10 dB under the mean channel energy (over ch^2 for the averaging)
    let mean = energy.iter().sum::<f64>() / ch as f64;
    if top > 0.0 && mixed < 0.1 * mean / ch as f64 {
        return interleaved.chunks(ch).map(|f| f.get(best).copied().unwrap_or(0.0)).collect();
    }
    mix
}
