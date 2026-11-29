use morse_decoder::read_wav;

fn write(path: &std::path::Path, ch: u16, sr: u32, frames: &[Vec<i16>]) {
    let spec = hound::WavSpec { channels: ch, sample_rate: sr, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    let mut w = hound::WavWriter::create(path, spec).unwrap();
    for f in frames {
        for &s in f {
            w.write_sample(s).unwrap();
        }
    }
    w.finalize().unwrap();
}

#[test]
fn mono_roundtrip() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("m.wav");
    write(&p, 1, 8000, &[vec![0], vec![16384], vec![-32767]]);
    let pcm = read_wav(&p).unwrap();
    assert_eq!(pcm.sr, 8000);
    assert_eq!(pcm.samples.len(), 3);
    assert!((pcm.samples[1] - 0.5).abs() < 1.0 / 32767.0 * 2.0);
    assert!((pcm.samples[2] + 1.0).abs() < 1e-3);
}

#[test]
fn stereo_is_channel_mean() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path().join("s.wav");
    write(&p, 2, 44100, &[vec![16384, 0], vec![-16384, -16384]]);
    let pcm = read_wav(&p).unwrap();
    assert_eq!(pcm.sr, 44100);
    assert_eq!(pcm.samples.len(), 2);
    assert!((pcm.samples[0] - 0.25).abs() < 1e-3);
    assert!((pcm.samples[1] + 0.5).abs() < 1e-3);
}

#[test]
fn missing_file_is_error() {
    assert!(read_wav(std::path::Path::new("/nonexistent/x.wav")).is_err());
}
