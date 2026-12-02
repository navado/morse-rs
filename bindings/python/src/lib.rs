//! Native part of the `morse_rs` Python package. The public API lives in
//! `python/morse_rs/__init__.py`, which converts samples to bytes and
//! configs to JSON; this module only moves bytes and JSON strings across
//! and releases the GIL while decoding.
//!
//! Errors: invalid arguments, configs, priors, snapshots and packs raise
//! `MorseError` (a `ValueError`); a file that cannot be read raises
//! `OSError`. A panic inside the decoder is caught here and raised as
//! `MorseError` (not pyo3's `PanicException`); a stream whose call panicked
//! is poisoned and refuses further calls.

use std::panic::{catch_unwind, AssertUnwindSafe};

use pyo3::create_exception;
use pyo3::exceptions::{PyOSError, PyValueError};
use pyo3::prelude::*;

use morse_bind::{PathError, StreamDecoder};

create_exception!(_native, MorseError, PyValueError, "Invalid input to the decoder, or an internal decoder error.");

fn morse_err(e: String) -> PyErr {
    MorseError::new_err(e)
}

fn panic_msg(p: Box<dyn std::any::Any + Send>) -> String {
    let m = p.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| p.downcast_ref::<String>().cloned()).unwrap_or_else(|| "unknown".into());
    format!("internal error (panic): {m}")
}

/// Run `f`, turning a panic into an `Err`.
fn caught<T>(f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|p| Err(panic_msg(p)))
}

/// Samples from bytes in the given layout (`"f32"` or `"i16"`, little endian).
fn samples_from(b: &[u8], dtype: &str) -> PyResult<Vec<f32>> {
    match dtype {
        "f32" => morse_bind::f32_from_le_bytes(b),
        "i16" => morse_bind::f32_from_i16_le_bytes(b),
        d => Err(format!("unknown dtype {d:?} (expected \"f32\" or \"i16\")")),
    }
    .map_err(morse_err)
}

/// Library version.
#[pyfunction]
fn version() -> &'static str {
    morse_bind::VERSION
}

/// Default configuration as JSON.
#[pyfunction]
fn default_config() -> String {
    morse_bind::default_config_json()
}

/// Batch-decode little-endian `samples` (`dtype` "f32" or "i16") at `sr`
/// Hz; result as JSON.
#[pyfunction]
#[pyo3(signature = (samples, sr, config=None, priors=None, dtype="f32"))]
fn decode_pcm(py: Python<'_>, samples: &[u8], sr: u32, config: Option<&str>, priors: Option<&str>, dtype: &str) -> PyResult<String> {
    let x = samples_from(samples, dtype)?;
    let (cfg, pri) = (config.map(str::to_owned), priors.map(str::to_owned));
    py.detach(move || {
        caught(|| match pri {
            None => morse_bind::decode_samples(x, sr, cfg.as_deref()),
            Some(p) => morse_bind::decode_samples_with_priors(x, sr, cfg.as_deref(), Some(&p)),
        })
    })
    .map(|r| morse_bind::to_json(&r))
    .map_err(morse_err)
}

/// Priors a JSON snapshot gives (`elapsed_s` None: by the wall clock).
#[pyfunction]
#[pyo3(signature = (snapshot, elapsed_s=None, half_life_s=None))]
fn priors_from_snapshot(snapshot: &str, elapsed_s: Option<f64>, half_life_s: Option<f64>) -> PyResult<String> {
    caught(|| morse_bind::priors_from_snapshot(snapshot, elapsed_s, half_life_s)).map_err(morse_err)
}

/// Multi-channel batch decode of little-endian `samples` at `sr` Hz:
/// a JSON array of `{id, freq_hz, snr_db, freq_range_hz, result}`.
#[pyfunction]
#[pyo3(signature = (samples, sr, config=None, dtype="f32"))]
fn decode_channels(py: Python<'_>, samples: &[u8], sr: u32, config: Option<&str>, dtype: &str) -> PyResult<String> {
    let x = samples_from(samples, dtype)?;
    let cfg = config.map(str::to_owned);
    py.detach(move || caught(|| morse_bind::decode_channels(x, sr, cfg.as_deref()))).map(|r| morse_bind::to_json(&r)).map_err(morse_err)
}

/// Batch-decode a file (WAV audio, or a `.y4m` video); result as JSON.
#[pyfunction]
#[pyo3(signature = (path, config=None))]
fn decode_file(py: Python<'_>, path: &str, config: Option<&str>) -> PyResult<String> {
    let (path, cfg) = (path.to_owned(), config.map(str::to_owned));
    let r = py.detach(move || catch_unwind(AssertUnwindSafe(|| morse_bind::decode_path_detailed(&path, cfg.as_deref()))));
    match r {
        Ok(Ok(r)) => Ok(morse_bind::to_json(&r)),
        Ok(Err(PathError::Io(m))) => Err(PyOSError::new_err(m)),
        Ok(Err(PathError::Config(m) | PathError::Decode(m))) => Err(morse_err(m)),
        Err(p) => Err(morse_err(panic_msg(p))),
    }
}

/// Load a language pack from `.mpk` bytes; returns its info as JSON.
#[pyfunction]
fn load_pack(data: &[u8]) -> PyResult<String> {
    caught(|| morse_bind::load_pack(data)).map(|p| morse_bind::to_json(&p)).map_err(morse_err)
}

/// Loaded packs (the built-in `en` first) as a JSON array.
#[pyfunction]
fn loaded_packs() -> String {
    morse_bind::to_json(&morse_bind::loaded_packs())
}

/// Streaming decoder; events come back as JSON arrays.
#[pyclass(module = "morse_rs._native")]
struct Stream {
    dec: StreamDecoder,
    /// A call panicked: refuse further calls.
    poisoned: bool,
}

impl Stream {
    fn run<T: Send>(&mut self, py: Python<'_>, f: impl FnOnce(&mut StreamDecoder) -> T + Send) -> PyResult<T> {
        if self.poisoned {
            return Err(morse_err("stream is unusable after an internal error (panic); create a new one".into()));
        }
        let dec = &mut self.dec;
        match py.detach(move || catch_unwind(AssertUnwindSafe(|| f(dec)))) {
            Ok(v) => Ok(v),
            Err(p) => {
                self.poisoned = true;
                Err(morse_err(panic_msg(p)))
            }
        }
    }
}

#[pymethods]
impl Stream {
    #[new]
    #[pyo3(signature = (sr, config=None, priors=None))]
    fn new(sr: u32, config: Option<&str>, priors: Option<&str>) -> PyResult<Self> {
        caught(|| match priors {
            None => morse_bind::new_stream(sr, config),
            Some(p) => morse_bind::new_stream_with_priors(sr, config, Some(p)),
        })
        .map(|dec| Self { dec, poisoned: false })
        .map_err(morse_err)
    }

    /// A decoder resuming a JSON snapshot.
    #[staticmethod]
    #[pyo3(signature = (sr, snapshot, config=None, half_life_s=None))]
    fn resume(sr: u32, snapshot: &str, config: Option<&str>, half_life_s: Option<f64>) -> PyResult<Self> {
        caught(|| morse_bind::resume_stream(sr, config, snapshot, half_life_s)).map(|dec| Self { dec, poisoned: false }).map_err(morse_err)
    }

    /// What the decoder has learned, as a JSON snapshot.
    #[pyo3(signature = (text_context=true))]
    fn snapshot(&mut self, py: Python<'_>, text_context: bool) -> PyResult<String> {
        self.run(py, |d| morse_bind::snapshot_json(d, text_context))
    }

    /// Feed little-endian bytes (`dtype` "f32" or "i16"); returns the events
    /// since the last call.
    #[pyo3(signature = (samples, dtype="f32"))]
    fn push(&mut self, py: Python<'_>, samples: &[u8], dtype: &str) -> PyResult<String> {
        let x = samples_from(samples, dtype)?;
        self.run(py, move |d| {
            d.push(&x);
            morse_bind::to_json(&d.poll())
        })
    }

    /// End of input: finalise everything; returns the remaining events.
    fn flush(&mut self, py: Python<'_>) -> PyResult<String> {
        self.run(py, |d| morse_bind::to_json(&d.flush()))
    }

    /// Final text followed by the provisional segments.
    fn text(&mut self, py: Python<'_>) -> PyResult<String> {
        self.run(py, |d| d.text())
    }

    fn sample_rate(&self) -> u32 {
        self.dec.sample_rate()
    }
}

#[pymodule]
fn _native(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("MorseError", m.py().get_type::<MorseError>())?;
    m.add_function(wrap_pyfunction!(version, m)?)?;
    m.add_function(wrap_pyfunction!(default_config, m)?)?;
    m.add_function(wrap_pyfunction!(decode_pcm, m)?)?;
    m.add_function(wrap_pyfunction!(decode_file, m)?)?;
    m.add_function(wrap_pyfunction!(decode_channels, m)?)?;
    m.add_function(wrap_pyfunction!(priors_from_snapshot, m)?)?;
    m.add_function(wrap_pyfunction!(load_pack, m)?)?;
    m.add_function(wrap_pyfunction!(loaded_packs, m)?)?;
    m.add_class::<Stream>()?;
    Ok(())
}
