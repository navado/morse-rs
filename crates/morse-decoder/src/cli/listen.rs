//! `morse listen`: the live session (`morse_decoder::live`) fed from the
//! default microphone (cargo feature `capture`, through cpal) or from a WAV
//! file through the same path (`--wav`, optionally paced with `--realtime`).
//!
//! The microphone host stamps chunks with the sample count (audio only: the
//! device clock is the shared clock). Enter on stdin re-decodes the window;
//! end of stdin (Ctrl-D) or `--seconds` stops and finalises.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::Result;
use morse_decoder::live::{LiveConfig, LiveEvent, LiveSession, LiveText};
use morse_decoder::{read_wav, DecoderConfig, StreamConfig};

pub struct ListenOpts {
    pub wav: Option<PathBuf>,
    pub realtime: bool,
    pub speed: f64,
    pub chunk_ms: u32,
    pub json: bool,
    pub no_redecode: bool,
    pub window_s: f64,
    pub seconds: Option<f64>,
    pub decoder: DecoderConfig,
}

struct Printer {
    json: bool,
    host: LiveText,
    out: std::io::Stdout,
}

impl Printer {
    fn emit(&mut self, evs: Vec<LiveEvent>) -> Result<()> {
        self.host.apply(&evs);
        let mut o = self.out.lock();
        for e in evs {
            if self.json {
                writeln!(o, "{}", serde_json::to_string(&e)?)?;
                continue;
            }
            match e {
                LiveEvent::Partial { t, text } if !text.trim().is_empty() => writeln!(o, "[{t:8.2}] partial  {}", text.trim())?,
                LiveEvent::Final { t, text } => writeln!(o, "[{t:8.2}] final    {}", text.trim())?,
                LiveEvent::Redecode { t, source, reason, start_s, end_s, ok, text } => {
                    let what = if ok { text.trim().to_string() } else { "(nothing confident)".into() };
                    writeln!(o, "[{t:8.2}] redecode {source:?} {reason:?} {start_s:.2}-{end_s:.2} s: {what}")?
                }
                LiveEvent::Gap { t, source, gap_s } => writeln!(o, "[{t:8.2}] gap      {source:?} {gap_s:+.3} s")?,
                LiveEvent::Light { t, roi, polarity } => writeln!(o, "[{t:8.2}] light    {roi:?} {polarity:?}")?,
                LiveEvent::LightLost { t } => writeln!(o, "[{t:8.2}] light lost")?,
                LiveEvent::Aligned { t, lag_s, corr } => writeln!(o, "[{t:8.2}] aligned  video lag {lag_s:+.3} s (r = {corr:.2})")?,
                _ => {}
            }
        }
        o.flush()?;
        Ok(())
    }

    fn done(&mut self) -> Result<()> {
        let mut o = self.out.lock();
        if self.json {
            writeln!(o, "{}", serde_json::json!({ "kind": "done", "text": self.host.final_text }))?;
        } else {
            writeln!(o, "text: {}", self.host.final_text)?;
        }
        Ok(())
    }
}

pub fn run(o: ListenOpts) -> Result<()> {
    let stream = StreamConfig { decoder: o.decoder, ..Default::default() };
    let cfg = LiveConfig { stream, redecode: !o.no_redecode, window_s: o.window_s.max(1.0), ..Default::default() };
    let mut s = LiveSession::new(cfg);
    let mut p = Printer { json: o.json, host: LiveText::default(), out: std::io::stdout() };
    match &o.wav {
        Some(path) => feed_wav(&mut s, &mut p, path, &o)?,
        None => mic(&mut s, &mut p, &o)?,
    }
    let evs = s.finish();
    p.emit(evs)?;
    p.done()
}

fn feed_wav(s: &mut LiveSession, p: &mut Printer, path: &Path, o: &ListenOpts) -> Result<()> {
    let pcm = read_wav(path)?;
    let chunk = ((pcm.sr as u64 * o.chunk_ms.max(1) as u64 / 1000) as usize).max(1);
    let start = Instant::now();
    let speed = if o.speed > 0.0 { o.speed } else { 1.0 };
    for (k, c) in pcm.samples.chunks(chunk).enumerate() {
        let t = (k * chunk) as f64 / pcm.sr as f64;
        if o.seconds.is_some_and(|m| t >= m) {
            break;
        }
        if o.realtime {
            // pace by absolute deadlines (a chunk is "captured" when it ends)
            let due = start + Duration::from_secs_f64((t + c.len() as f64 / pcm.sr as f64) / speed);
            if let Some(d) = due.checked_duration_since(Instant::now()) {
                std::thread::sleep(d);
            }
        }
        s.push_audio(t, c, pcm.sr);
        p.emit(s.poll())?;
    }
    if o.realtime {
        // background re-decodes finish while a live host keeps listening
        s.sync();
        p.emit(s.poll())?;
    }
    Ok(())
}

#[cfg(not(feature = "capture"))]
fn mic(_: &mut LiveSession, _: &mut Printer, _: &ListenOpts) -> Result<()> {
    anyhow::bail!("this build has no microphone input: rebuild with `--features capture`, or pass --wav FILE")
}

#[cfg(feature = "capture")]
fn mic(s: &mut LiveSession, p: &mut Printer, o: &ListenOpts) -> Result<()> {
    use std::sync::mpsc;

    use anyhow::{bail, Context};
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

    let host = cpal::default_host();
    let dev = host.default_input_device().context("no default input device")?;
    let sc = dev.default_input_config().context("input device configuration")?;
    let sr = sc.sample_rate().0;
    let ch = sc.channels().max(1) as usize;
    let (tx, rx) = mpsc::sync_channel::<Vec<f32>>(512);
    let err = |e: cpal::StreamError| eprintln!("audio input error: {e}");
    let config: cpal::StreamConfig = sc.config();
    let stream = match sc.sample_format() {
        cpal::SampleFormat::F32 => {
            let tx = tx.clone();
            dev.build_input_stream(
                &config,
                move |d: &[f32], _: &cpal::InputCallbackInfo| {
                    let _ = tx.try_send(mono(d, ch, |v| v));
                },
                err,
                None,
            )?
        }
        cpal::SampleFormat::I16 => {
            let tx = tx.clone();
            dev.build_input_stream(
                &config,
                move |d: &[i16], _: &cpal::InputCallbackInfo| {
                    let _ = tx.try_send(mono(d, ch, |v| v as f32 / 32768.0));
                },
                err,
                None,
            )?
        }
        cpal::SampleFormat::U16 => {
            let tx = tx.clone();
            dev.build_input_stream(
                &config,
                move |d: &[u16], _: &cpal::InputCallbackInfo| {
                    let _ = tx.try_send(mono(d, ch, |v| (v as f32 - 32768.0) / 32768.0));
                },
                err,
                None,
            )?
        }
        f => bail!("unsupported input sample format {f:?}"),
    };
    drop(tx);
    // stdin: a line re-decodes the window, end of input stops
    let (ctx, crx) = mpsc::channel::<bool>();
    std::thread::spawn(move || {
        let mut line = String::new();
        loop {
            line.clear();
            match std::io::stdin().read_line(&mut line) {
                Ok(0) | Err(_) => {
                    let _ = ctx.send(false);
                    break;
                }
                Ok(_) => {
                    if ctx.send(true).is_err() {
                        break;
                    }
                }
            }
        }
    });
    stream.play()?;
    eprintln!("listening at {sr} Hz ({ch} ch); Enter re-decodes the last {:.0} s, Ctrl-D stops", s.config().window_s);
    let mut n = 0u64;
    loop {
        if o.seconds.is_some_and(|m| n as f64 / sr as f64 >= m) {
            break;
        }
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(x) => {
                s.push_audio(n as f64 / sr as f64, &x, sr);
                n += x.len() as u64;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
        match crx.try_recv() {
            Ok(true) => s.request_redecode(),
            Ok(false) => break,
            Err(_) => {}
        }
        p.emit(s.poll())?;
    }
    drop(stream);
    Ok(())
}

#[cfg(feature = "capture")]
fn mono<T: Copy>(d: &[T], ch: usize, f: impl Fn(T) -> f32) -> Vec<f32> {
    d.chunks(ch).map(|fr| fr.iter().map(|&v| f(v)).sum::<f32>() / ch as f32).collect()
}
