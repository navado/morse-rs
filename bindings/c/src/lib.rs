//! C ABI of the Morse decoder.
//!
//! Conventions:
//! - Configuration is a NUL-terminated JSON object (or `NULL` for defaults),
//!   merged over the defaults; see `morse_default_config`. New decoder
//!   settings therefore need no ABI change.
//! - Results are JSON strings owned by the caller: release them with
//!   `morse_string_free`. `NULL` means failure; `morse_last_error` then
//!   describes it (per thread, valid until the next call on that thread).
//! - A `MorseStream` is not thread-safe; use one per thread or lock around it.
//! - Panics never cross the boundary: they are reported as errors. A
//!   stream whose call panicked is poisoned: every later call on it fails
//!   (free it and create a new one). This needs unwinding, so build the
//!   library with the `release` or `mobile` profile, not `lite`.
//! - Sample rates: 1000..=384000 Hz. Numeric settings are range-checked.

use std::cell::RefCell;
use std::ffi::{c_char, CStr, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};

use morse_decoder::StreamDecoder;

/// Version of the binary interface: bumped when a function changes its
/// signature or meaning (additions keep it). Compare with
/// `morse_abi_version()` at run time.
pub const MORSE_ABI_VERSION: u32 = 1;
const _: () = assert!(MORSE_ABI_VERSION == morse_bind::ABI_VERSION);

/// Streaming decoder handle (opaque).
pub struct MorseStream {
    dec: StreamDecoder,
    /// A call panicked: the decoder state may be inconsistent.
    poisoned: bool,
}

impl MorseStream {
    fn new(dec: StreamDecoder) -> *mut MorseStream {
        Box::into_raw(Box::new(MorseStream { dec, poisoned: false }))
    }
}

thread_local! {
    static LAST_ERROR: RefCell<Option<CString>> = const { RefCell::new(None) };
}

fn set_error(msg: String) {
    let c = CString::new(msg.replace('\0', " ")).unwrap_or_default();
    LAST_ERROR.with(|e| *e.borrow_mut() = Some(c));
}

fn clear_error() {
    LAST_ERROR.with(|e| *e.borrow_mut() = None);
}

/// Run `f`, turning errors and panics into `None` plus `morse_last_error`.
fn guard<T>(f: impl FnOnce() -> Result<T, String>) -> Option<T> {
    guard_panic(f).0
}

/// `guard`, also telling whether `f` panicked.
fn guard_panic<T>(f: impl FnOnce() -> Result<T, String>) -> (Option<T>, bool) {
    clear_error();
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(Ok(v)) => (Some(v), false),
        Ok(Err(e)) => {
            set_error(e);
            (None, false)
        }
        Err(p) => {
            let m = p.downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| p.downcast_ref::<String>().cloned()).unwrap_or_else(|| "unknown".into());
            set_error(format!("internal error (panic): {m}"));
            (None, true)
        }
    }
}

/// Run `f` on a live stream; a panic poisons it.
///
/// # Safety
/// `s` is NULL or a pointer from a `morse_stream_*` constructor, not freed.
unsafe fn with_stream<T>(s: *mut MorseStream, f: impl FnOnce(&mut StreamDecoder) -> Result<T, String>) -> Option<T> {
    let Some(st) = s.as_mut() else {
        clear_error();
        set_error("stream is NULL".into());
        return None;
    };
    if st.poisoned {
        clear_error();
        set_error("stream is unusable after an internal error (panic); free it and create a new one".into());
        return None;
    }
    let (r, panicked) = guard_panic(|| f(&mut st.dec));
    st.poisoned |= panicked;
    r
}

fn out(s: String) -> *mut c_char {
    CString::new(s.replace('\0', " ")).map_or(std::ptr::null_mut(), CString::into_raw)
}

/// # Safety
/// `p` is NULL or a NUL-terminated string.
unsafe fn opt_str<'a>(p: *const c_char, what: &str) -> Result<Option<&'a str>, String> {
    if p.is_null() {
        return Ok(None);
    }
    CStr::from_ptr(p).to_str().map(Some).map_err(|_| format!("{what} is not valid UTF-8"))
}

/// # Safety
/// `ptr` is NULL (with `n == 0`) or points to `n` readable floats.
unsafe fn samples<'a>(ptr: *const f32, n: usize) -> Result<&'a [f32], String> {
    match (ptr.is_null(), n) {
        (_, 0) => Ok(&[]),
        (true, _) => Err("samples is NULL".into()),
        (false, n) => Ok(std::slice::from_raw_parts(ptr, n)),
    }
}

/// Library version, e.g. `"0.1.0"`. Static string: do not free.
#[no_mangle]
pub extern "C" fn morse_version() -> *const c_char {
    static V: &str = concat!(env!("CARGO_PKG_VERSION"), "\0");
    V.as_ptr().cast()
}

/// Version of the binary interface this library implements
/// (`MORSE_ABI_VERSION` of its header).
#[no_mangle]
pub extern "C" fn morse_abi_version() -> u32 {
    MORSE_ABI_VERSION
}

/// Description of the last failure on this thread, or NULL. Owned by the
/// library: valid until the next `morse_*` call on this thread.
#[no_mangle]
pub extern "C" fn morse_last_error() -> *const c_char {
    LAST_ERROR.with(|e| e.borrow().as_ref().map_or(std::ptr::null(), |c| c.as_ptr()))
}

/// Release a string returned by this library. NULL is ignored.
///
/// # Safety
/// `s` is NULL or was returned by a `morse_*` function and not freed yet.
#[no_mangle]
pub unsafe extern "C" fn morse_string_free(s: *mut c_char) {
    if !s.is_null() {
        drop(CString::from_raw(s));
    }
}

/// Default configuration as JSON (stream settings with the decoder settings
/// under `"decoder"`). Every key may be passed back, flat or nested.
#[no_mangle]
pub extern "C" fn morse_default_config() -> *mut c_char {
    out(morse_bind::default_config_json())
}

/// Batch-decode `n` mono samples at `sample_rate` Hz (1000..=384000). Returns
/// the result as JSON `{"text","raw","carrier_hz","wpm","snr_db","timing_misfit",
/// "status"}`, plus `"segments"` (alphabet per stretch, with several packs)
/// and `"tokens"` (recognised codes, with code packs) and `"warnings"` (e.g.
/// keying outside 5-60 WPM) when not empty; NULL on error. Decodes one
/// carrier, the strongest keyed one: a `"channels"` value other than the
/// default `"all"` is an error (see `morse_decode_pcm_channels`).
///
/// # Safety
/// `samples` points to `n` readable floats; `config_json` is NULL or a
/// NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn morse_decode_pcm(samples_ptr: *const f32, n: usize, sample_rate: u32, config_json: *const c_char) -> *mut c_char {
    guard(|| {
        let x = samples(samples_ptr, n)?.to_vec();
        let cfg = opt_str(config_json, "config")?;
        morse_bind::decode_samples(x, sample_rate, cfg).map(|r| morse_bind::to_json(&r))
    })
    .map_or(std::ptr::null_mut(), out)
}

/// Batch-decode a file: WAV audio (any channel count, mixed to mono), or a
/// `.y4m` video (YUV4MPEG2) through the video front end; the name is kept
/// for compatibility. JSON as `morse_decode_pcm`, or NULL on error.
///
/// # Safety
/// `path` is a NUL-terminated string; `config_json` NULL or NUL-terminated.
#[no_mangle]
pub unsafe extern "C" fn morse_decode_file(path: *const c_char, config_json: *const c_char) -> *mut c_char {
    guard(|| {
        let p = opt_str(path, "path")?.ok_or("path is NULL")?;
        let cfg = opt_str(config_json, "config")?;
        morse_bind::decode_path(p, cfg).map(|r| morse_bind::to_json(&r))
    })
    .map_or(std::ptr::null_mut(), out)
}

/// New streaming decoder for mono audio at `sample_rate` Hz (1000..=384000).
/// NULL on error. Besides the decoder settings, the config accepts `"pin_hz"`
/// (between 0 and the Nyquist frequency) to fix the decoder to one carrier.
/// A stream follows one carrier: a `"channels"` value other than the
/// default is an error. Free with `morse_stream_free`.
///
/// # Safety
/// `config_json` is NULL or a NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn morse_stream_new(sample_rate: u32, config_json: *const c_char) -> *mut MorseStream {
    guard(|| {
        let cfg = opt_str(config_json, "config")?;
        morse_bind::new_stream(sample_rate, cfg).map(MorseStream::new)
    })
    .unwrap_or(std::ptr::null_mut())
}

/// Release a stream decoder. NULL is ignored.
///
/// # Safety
/// `s` is NULL or from `morse_stream_new`, not used afterwards.
#[no_mangle]
pub unsafe extern "C" fn morse_stream_free(s: *mut MorseStream) {
    if !s.is_null() {
        drop(Box::from_raw(s));
    }
}

/// Feed `n` samples. Work happens here, on a fixed grid of stream time, so
/// the events do not depend on chunk sizes. Returns 0, or -1 on error. After
/// an internal error (a caught panic) the stream is poisoned: every later
/// call on it fails; free it.
///
/// # Safety
/// `s` from `morse_stream_new`; `samples` points to `n` readable floats.
#[no_mangle]
pub unsafe extern "C" fn morse_stream_push(s: *mut MorseStream, samples_ptr: *const f32, n: usize) -> i32 {
    with_stream(s, |d| {
        d.push(samples(samples_ptr, n)?);
        Ok(())
    })
    .map_or(-1, |_| 0)
}

/// # Safety
/// As `with_stream`.
unsafe fn events(s: *mut MorseStream, flush: bool) -> *mut c_char {
    with_stream(s, |d| {
        let ev = if flush { d.flush() } else { d.poll() };
        Ok(morse_bind::to_json(&ev))
    })
    .map_or(std::ptr::null_mut(), out)
}

/// Events since the last poll, as a JSON array. Each event has a `"kind"`:
/// `partial {seg,text,raw,start_s,end_s}`, `revise {seg,text,raw}`,
/// `final {seg,text,raw}`, `meta {status,carrier_hz,wpm,snr_db}`, and
/// `code {token}` with code packs. Host contract: keep the final text and
/// a map seg -> text of non-final segments; show final text + map values in
/// seg order. NULL on error.
///
/// # Safety
/// `s` from `morse_stream_new`.
#[no_mangle]
pub unsafe extern "C" fn morse_stream_poll(s: *mut MorseStream) -> *mut c_char {
    events(s, false)
}

/// End of input: finalise everything (stream time continues) and return the
/// remaining events as with `morse_stream_poll`.
///
/// # Safety
/// `s` from `morse_stream_new`.
#[no_mangle]
pub unsafe extern "C" fn morse_stream_flush(s: *mut MorseStream) -> *mut c_char {
    events(s, true)
}

/// Text as a host following the event contract would show it now (final
/// text followed by the provisional segments). Plain UTF-8, not JSON.
///
/// # Safety
/// `s` from `morse_stream_new`.
#[no_mangle]
pub unsafe extern "C" fn morse_stream_text(s: *const MorseStream) -> *mut c_char {
    with_stream(s.cast_mut(), |d| Ok(d.text())).map_or(std::ptr::null_mut(), out)
}

fn new_handle(f: impl FnOnce() -> Result<StreamDecoder, String>) -> *mut MorseStream {
    guard(|| f().map(MorseStream::new)).unwrap_or(std::ptr::null_mut())
}

/// New streaming decoder starting from manual priors, a JSON object:
/// `{"wpm","carrier_hz","alphabet","packs","codes","polarity","front_end","weight"}`
/// (all optional; `alphabet` is a pack id, table id or script such as
/// `"cyrillic"`). NULL priors: as `morse_stream_new`. NULL on error.
///
/// # Safety
/// `config_json` and `priors_json` are NULL or NUL-terminated strings.
#[no_mangle]
pub unsafe extern "C" fn morse_stream_new_with_priors(sample_rate: u32, config_json: *const c_char, priors_json: *const c_char) -> *mut MorseStream {
    new_handle(|| morse_bind::new_stream_with_priors(sample_rate, opt_str(config_json, "config")?, opt_str(priors_json, "priors")?))
}

/// New streaming decoder resuming a snapshot (JSON from
/// `morse_stream_snapshot`, any supported version). Its beliefs fade with
/// the time since it was taken, half-life `half_life_s` (<= 0: default
/// 600 s). An unknown (newer) version is an error. NULL on error.
///
/// # Safety
/// `config_json` is NULL or NUL-terminated; `snapshot_json` NUL-terminated.
#[no_mangle]
pub unsafe extern "C" fn morse_stream_resume(sample_rate: u32, config_json: *const c_char, snapshot_json: *const c_char, half_life_s: f64) -> *mut MorseStream {
    new_handle(|| {
        let snap = opt_str(snapshot_json, "snapshot")?.ok_or("snapshot is NULL")?;
        morse_bind::resume_stream(sample_rate, opt_str(config_json, "config")?, snap, (half_life_s > 0.0).then_some(half_life_s))
    })
}

/// What the decoder has learned (carrier, speed, levels, alphabets), as a
/// versioned JSON snapshot; not the audio. `include_text` 0 leaves the last
/// decoded characters out. NULL on error.
///
/// # Safety
/// `s` from `morse_stream_new` (or `_with_priors` / `_resume`).
#[no_mangle]
pub unsafe extern "C" fn morse_stream_snapshot(s: *const MorseStream, include_text: i32) -> *mut c_char {
    with_stream(s.cast_mut(), |d| Ok(morse_bind::snapshot_json(d, include_text != 0))).map_or(std::ptr::null_mut(), out)
}

/// `morse_decode_pcm` with manual priors (JSON as in
/// `morse_stream_new_with_priors`).
///
/// # Safety
/// `samples` points to `n` readable floats; the strings are NULL or
/// NUL-terminated.
#[no_mangle]
pub unsafe extern "C" fn morse_decode_pcm_with_priors(samples_ptr: *const f32, n: usize, sample_rate: u32, config_json: *const c_char, priors_json: *const c_char) -> *mut c_char {
    guard(|| {
        let x = samples(samples_ptr, n)?.to_vec();
        morse_bind::decode_samples_with_priors(x, sample_rate, opt_str(config_json, "config")?, opt_str(priors_json, "priors")?).map(|r| morse_bind::to_json(&r))
    })
    .map_or(std::ptr::null_mut(), out)
}

/// The priors a snapshot gives `elapsed_s` after it was taken (< 0: by
/// the wall clock), half-life `half_life_s` (<= 0: default), as JSON for
/// `morse_decode_pcm_with_priors`. NULL on error.
///
/// # Safety
/// `snapshot_json` is a NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn morse_priors_from_snapshot(snapshot_json: *const c_char, elapsed_s: f64, half_life_s: f64) -> *mut c_char {
    guard(|| {
        let snap = opt_str(snapshot_json, "snapshot")?.ok_or("snapshot is NULL")?;
        morse_bind::priors_from_snapshot(snap, (elapsed_s >= 0.0).then_some(elapsed_s), (half_life_s > 0.0).then_some(half_life_s))
    })
    .map_or(std::ptr::null_mut(), out)
}

/// Load a language pack from `len` bytes of an `.mpk` file (the
/// repository's `packs/`; only `en` is built in). Its id can then be named
/// in a config's `"packs"`, e.g. `{"packs":["en","ru"]}`. Returns
/// `{"id","name","lang","table"}` as JSON, or NULL on error. Loading the
/// same pack again is free.
///
/// # Safety
/// `bytes` points to `len` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn morse_pack_load(bytes: *const u8, len: usize) -> *mut c_char {
    guard(|| {
        if bytes.is_null() {
            return Err("pack bytes are NULL".into());
        }
        morse_bind::load_pack(std::slice::from_raw_parts(bytes, len)).map(|p| morse_bind::to_json(&p))
    })
    .map_or(std::ptr::null_mut(), out)
}

/// `morse_pack_load` from a file path.
///
/// # Safety
/// `path` is a NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn morse_pack_load_file(path: *const c_char) -> *mut c_char {
    guard(|| {
        let p = opt_str(path, "path")?.ok_or("path is NULL")?;
        morse_bind::load_pack_file(p).map(|p| morse_bind::to_json(&p))
    })
    .map_or(std::ptr::null_mut(), out)
}

/// Multi-channel batch decode of `n` mono samples at `sample_rate` Hz:
/// every carrier the config's `"channels"` selects (`"all"`, the default;
/// `"strongest"`; `{"top_n":{"n":N,"min_snr_db":dB}}`), each decoded on its
/// own. Returns a JSON array, strongest first, of
/// `{"id","freq_hz","snr_db","freq_range_hz":[lo,hi],"result"}` where
/// `result` is a result as from `morse_decode_pcm`; `[]` when no carrier
/// is found. Tone input only (no tap front end). NULL on error.
///
/// # Safety
/// `samples` points to `n` readable floats; `config_json` is NULL or a
/// NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn morse_decode_pcm_channels(samples_ptr: *const f32, n: usize, sample_rate: u32, config_json: *const c_char) -> *mut c_char {
    guard(|| {
        let x = samples(samples_ptr, n)?.to_vec();
        let cfg = opt_str(config_json, "config")?;
        morse_bind::decode_channels(x, sample_rate, cfg).map(|r| morse_bind::to_json(&r))
    })
    .map_or(std::ptr::null_mut(), out)
}

/// Every loaded language pack, the built-in `en` first, as a JSON array of
/// `{"id","name","lang","table"}`. NULL on error.
#[no_mangle]
pub extern "C" fn morse_loaded_packs() -> *mut c_char {
    guard(|| Ok(morse_bind::to_json(&morse_bind::loaded_packs()))).map_or(std::ptr::null_mut(), out)
}

#[cfg(test)]
mod tests {
    use super::*;

    unsafe fn take(p: *mut c_char) -> String {
        assert!(!p.is_null(), "{:?}", CStr::from_ptr(morse_last_error()));
        let s = CStr::from_ptr(p).to_str().unwrap().to_string();
        morse_string_free(p);
        s
    }

    #[test]
    fn errors_are_reported() {
        unsafe {
            let bad = CString::new(r#"{"nope":1}"#).unwrap();
            assert!(morse_stream_new(8000, bad.as_ptr()).is_null());
            let e = CStr::from_ptr(morse_last_error()).to_str().unwrap();
            assert!(e.contains("nope"), "{e}");
            assert!(morse_decode_pcm(std::ptr::null(), 5, 8000, std::ptr::null()).is_null());
            assert_eq!(morse_stream_push(std::ptr::null_mut(), std::ptr::null(), 0), -1);
            let s = take(morse_decode_pcm(std::ptr::null(), 0, 8000, std::ptr::null()));
            assert!(s.contains("no_signal"), "{s}");
            assert!(morse_last_error().is_null());
            let p = CString::new("/nonexistent.wav").unwrap();
            assert!(morse_decode_file(p.as_ptr(), std::ptr::null()).is_null());
        }
    }

    #[test]
    fn session_calls() {
        unsafe {
            let p = CString::new(r#"{"wpm":18,"carrier_hz":650}"#).unwrap();
            let s = morse_stream_new_with_priors(8000, std::ptr::null(), p.as_ptr());
            assert!(!s.is_null());
            let snap = take(morse_stream_snapshot(s, 1));
            assert!(snap.contains("\"wpm\":18"), "{snap}");
            morse_stream_free(s);
            let c = CString::new(snap).unwrap();
            let r = morse_stream_resume(8000, std::ptr::null(), c.as_ptr(), 0.0);
            assert!(!r.is_null());
            morse_stream_free(r);
            let pj = take(morse_priors_from_snapshot(c.as_ptr(), 0.0, 0.0));
            assert!(pj.contains("\"carrier_hz\":650"), "{pj}");
            let bad = CString::new(r#"{"version":7,"header":{}}"#).unwrap();
            assert!(morse_stream_resume(8000, std::ptr::null(), bad.as_ptr(), 0.0).is_null());
            assert!(CStr::from_ptr(morse_last_error()).to_str().unwrap().contains("newer"));
            assert!(morse_stream_resume(8000, std::ptr::null(), std::ptr::null(), 0.0).is_null());
            let badp = CString::new(r#"{"speed":3}"#).unwrap();
            assert!(morse_decode_pcm_with_priors(std::ptr::null(), 0, 8000, std::ptr::null(), badp.as_ptr()).is_null());
            assert!(morse_stream_snapshot(std::ptr::null(), 1).is_null());
        }
    }

    #[test]
    fn panics_poison_the_stream() {
        unsafe {
            let s = morse_stream_new(8000, std::ptr::null());
            assert!(!s.is_null());
            let x = [0.0f32; 800];
            assert_eq!(morse_stream_push(s, x.as_ptr(), x.len()), 0);
            assert!(with_stream::<()>(s, |_| panic!("boom")).is_none());
            assert!(CStr::from_ptr(morse_last_error()).to_str().unwrap().contains("boom"));
            assert_eq!(morse_stream_push(s, x.as_ptr(), x.len()), -1);
            assert!(CStr::from_ptr(morse_last_error()).to_str().unwrap().contains("unusable"));
            assert!(morse_stream_poll(s).is_null());
            assert!(morse_stream_text(s).is_null());
            assert!(morse_stream_snapshot(s, 1).is_null());
            morse_stream_free(s);
        }
    }

    #[test]
    fn packs_load() {
        unsafe {
            let b = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../packs/ru.mpk")).unwrap();
            let j = take(morse_pack_load(b.as_ptr(), b.len()));
            assert!(j.contains("\"id\":\"ru\""), "{j}");
            assert!(morse_pack_load(b.as_ptr(), 37).is_null());
            assert!(CStr::from_ptr(morse_last_error()).to_str().unwrap().contains("invalid pack"));
            let p = CString::new("/nonexistent.mpk").unwrap();
            assert!(morse_pack_load_file(p.as_ptr()).is_null());
            let s = morse_stream_new(8000, c"{\"packs\":[\"en\",\"ru\"]}".as_ptr());
            assert!(!s.is_null());
            morse_stream_free(s);
            let x = morse_bind::fixtures::render_text(morse_bind::fixtures::RU_TEXT, "cyrillic-ru", 20.0, 8000).unwrap();
            let r = take(morse_decode_pcm(x.as_ptr(), x.len(), 8000, c"{\"packs\":[\"ru\"]}".as_ptr()));
            assert!(r.contains(&format!("\"text\":\"{}\"", morse_bind::fixtures::RU_TEXT)), "{r}");
        }
    }

    #[test]
    fn multi_channel_and_channels_key() {
        unsafe {
            let x = morse_bind::fixtures::render_text("CQ DE W1ABC", "itu", 20.0, 8000).unwrap();
            let all = take(morse_decode_pcm_channels(x.as_ptr(), x.len(), 8000, std::ptr::null()));
            assert!(all.starts_with(r#"[{"id":0,"freq_hz":"#) && all.contains(r#""text":"CQ DE W1ABC""#), "{all}");
            let strongest = c"{\"channels\":\"strongest\"}";
            let one = take(morse_decode_pcm_channels(x.as_ptr(), x.len(), 8000, strongest.as_ptr()));
            assert_eq!(one.matches(r#""freq_range_hz""#).count(), 1, "{one}");
            assert_eq!(take(morse_decode_pcm_channels(std::ptr::null(), 0, 8000, std::ptr::null())), "[]");
            assert!(morse_decode_pcm_channels(x.as_ptr(), x.len(), 100, std::ptr::null()).is_null());
            // single-result calls and streams point at the multi-channel call
            assert!(morse_decode_pcm(x.as_ptr(), x.len(), 8000, strongest.as_ptr()).is_null());
            assert!(CStr::from_ptr(morse_last_error()).to_str().unwrap().contains("morse_decode_pcm_channels"));
            assert!(morse_stream_new(8000, strongest.as_ptr()).is_null());
            assert!(CStr::from_ptr(morse_last_error()).to_str().unwrap().contains("stream"));
            let s = morse_stream_new(8000, c"{\"channels\":\"all\"}".as_ptr());
            assert!(!s.is_null());
            morse_stream_free(s);
            let packs = take(morse_loaded_packs());
            assert!(packs.starts_with(r#"[{"id":"en""#), "{packs}");
        }
    }

    #[test]
    fn version_and_defaults() {
        unsafe {
            assert_eq!(morse_abi_version(), MORSE_ABI_VERSION);
            assert_eq!(CStr::from_ptr(morse_version()).to_str().unwrap(), env!("CARGO_PKG_VERSION"));
            assert!(take(morse_default_config()).contains("\"decoder\""));
        }
    }
}
