//! Native part of the `morse_rs` Python package. The public API lives in
//! `python/morse_rs/__init__.py`, which converts samples to little-endian
//! float32 bytes and configs to JSON; this module only moves bytes and JSON
//! strings across and releases the GIL while decoding.

use pyo3::exceptions::{PyOSError, PyValueError};
use pyo3::prelude::*;

use morse_bind::StreamDecoder;

fn value_err(e: String) -> PyErr {
    PyValueError::new_err(e)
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

/// Batch-decode little-endian float32 `samples` at `sr` Hz; result as JSON.
#[pyfunction]
#[pyo3(signature = (samples, sr, config=None, priors=None))]
fn decode_pcm(py: Python<'_>, samples: &[u8], sr: u32, config: Option<&str>, priors: Option<&str>) -> PyResult<String> {
    let x = morse_bind::f32_from_le_bytes(samples).map_err(value_err)?;
    let (cfg, pri) = (config.map(str::to_owned), priors.map(str::to_owned));
    py.detach(move || match pri {
        None => morse_bind::decode_samples(x, sr, cfg.as_deref()),
        Some(p) => morse_bind::decode_samples_with_priors(x, sr, cfg.as_deref(), Some(&p)),
    })
    .map(|r| morse_bind::to_json(&r))
    .map_err(value_err)
}

/// Priors a JSON snapshot gives (`elapsed_s` None: by the wall clock).
#[pyfunction]
#[pyo3(signature = (snapshot, elapsed_s=None, half_life_s=None))]
fn priors_from_snapshot(snapshot: &str, elapsed_s: Option<f64>, half_life_s: Option<f64>) -> PyResult<String> {
    morse_bind::priors_from_snapshot(snapshot, elapsed_s, half_life_s).map_err(value_err)
}

/// Batch-decode an audio file (WAV); result as JSON.
#[pyfunction]
#[pyo3(signature = (path, config=None))]
fn decode_file(py: Python<'_>, path: &str, config: Option<&str>) -> PyResult<String> {
    morse_bind::decoder_config(config).map_err(value_err)?;
    let (path, cfg) = (path.to_owned(), config.map(str::to_owned));
    py.detach(move || morse_bind::decode_path(&path, cfg.as_deref())).map(|r| morse_bind::to_json(&r)).map_err(PyOSError::new_err)
}

/// Streaming decoder; events come back as JSON arrays.
#[pyclass(module = "morse_rs._native")]
struct Stream {
    dec: StreamDecoder,
}

#[pymethods]
impl Stream {
    #[new]
    #[pyo3(signature = (sr, config=None, priors=None))]
    fn new(sr: u32, config: Option<&str>, priors: Option<&str>) -> PyResult<Self> {
        match priors {
            None => morse_bind::new_stream(sr, config),
            Some(p) => morse_bind::new_stream_with_priors(sr, config, Some(p)),
        }
        .map(|dec| Self { dec })
        .map_err(value_err)
    }

    /// A decoder resuming a JSON snapshot.
    #[staticmethod]
    #[pyo3(signature = (sr, snapshot, config=None, half_life_s=None))]
    fn resume(sr: u32, snapshot: &str, config: Option<&str>, half_life_s: Option<f64>) -> PyResult<Self> {
        morse_bind::resume_stream(sr, config, snapshot, half_life_s).map(|dec| Self { dec }).map_err(value_err)
    }

    /// What the decoder has learned, as a JSON snapshot.
    #[pyo3(signature = (text_context=true))]
    fn snapshot(&self, text_context: bool) -> String {
        morse_bind::snapshot_json(&self.dec, text_context)
    }

    /// Feed little-endian float32 bytes; returns the events since the last call.
    fn push(&mut self, py: Python<'_>, samples: &[u8]) -> PyResult<String> {
        let x = morse_bind::f32_from_le_bytes(samples).map_err(value_err)?;
        let dec = &mut self.dec;
        Ok(py.detach(move || {
            dec.push(&x);
            morse_bind::to_json(&dec.poll())
        }))
    }

    /// End of input: finalise everything; returns the remaining events.
    fn flush(&mut self, py: Python<'_>) -> String {
        let dec = &mut self.dec;
        py.detach(move || morse_bind::to_json(&dec.flush()))
    }

    /// Final text followed by the provisional segments.
    fn text(&self) -> String {
        self.dec.text()
    }

    fn sample_rate(&self) -> u32 {
        self.dec.sample_rate()
    }
}

#[pymodule]
fn _native(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(version, m)?)?;
    m.add_function(wrap_pyfunction!(default_config, m)?)?;
    m.add_function(wrap_pyfunction!(decode_pcm, m)?)?;
    m.add_function(wrap_pyfunction!(decode_file, m)?)?;
    m.add_function(wrap_pyfunction!(priors_from_snapshot, m)?)?;
    m.add_class::<Stream>()?;
    Ok(())
}
