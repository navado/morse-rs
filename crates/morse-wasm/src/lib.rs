//! Minimal C ABI over the decoder, usable from WebAssembly or any FFI host.
//!
//! Memory: the host allocates a float buffer with `md_alloc`, writes PCM into
//! it and passes the pointer. Text results (JSON, UTF-8) are kept inside the
//! handle (or a global for batch) and read via `md_out_ptr` / `md_out_len`
//! until the next call on the same handle.
//!
//! Errors: the legacy exports (`md_new`, `md_decode`, `md_pack_load`, ...)
//! keep their signatures; on bad input (a sample rate outside
//! 1000..=384000 Hz, a carrier above Nyquist, invalid UTF-8, a corrupt
//! pack) they return null / -1 / an empty result instead of trapping, and
//! `md_last_error` puts the reason in the global output. Allocations that
//! cannot be satisfied return null instead of trapping.

use std::cell::RefCell;

use morse_decoder::{check_carrier, check_sample_rate, decode_pcm, ActivePacks, CarrierSearch, DecoderConfig, Pcm, StreamConfig, StreamDecoder};

pub struct Handle {
    dec: StreamDecoder,
    out: String,
}

thread_local! {
    static OUT: RefCell<String> = const { RefCell::new(String::new()) };
    /// Reason of the last failed call (`md_last_error`).
    static LAST_ERR: RefCell<String> = const { RefCell::new(String::new()) };
    /// Packs active for decoders created from now on (`md_set_packs`).
    static PACKS: RefCell<ActivePacks> = RefCell::new(ActivePacks::default());
}

fn decoder_config() -> DecoderConfig {
    DecoderConfig { packs: PACKS.with(|p| *p.borrow()), ..Default::default() }
}

fn stream_config() -> StreamConfig {
    StreamConfig { decoder: decoder_config(), ..Default::default() }
}

/// Record a failure for `md_last_error`; returns `r` for chaining.
fn fail<T>(msg: impl Into<String>, r: T) -> T {
    LAST_ERR.with(|e| *e.borrow_mut() = msg.into());
    r
}

fn ok() {
    LAST_ERR.with(|e| e.borrow_mut().clear());
}

/// A zeroed buffer of `n` items leaked to the host, or null when memory
/// cannot grow that far (instead of a trap).
fn alloc_zeroed<T: Copy + Default>(n: usize) -> *mut T {
    let mut v: Vec<T> = Vec::new();
    if v.try_reserve_exact(n).is_err() {
        return fail(format!("cannot allocate {n} items"), std::ptr::null_mut());
    }
    v.resize(n, T::default());
    let mut v = std::mem::ManuallyDrop::new(v);
    debug_assert_eq!(v.capacity(), n);
    v.as_mut_ptr()
}

/// Why the last call that can fail failed, into the global output
/// (`md_global_ptr`); returns its length. Such calls clear it when they
/// succeed, so 0 means the last one succeeded.
#[no_mangle]
pub extern "C" fn md_last_error() -> usize {
    set_out(LAST_ERR.with(|e| e.borrow().clone()))
}

/// Version of the exports' interface (`morse_bind::ABI_VERSION`).
#[no_mangle]
pub extern "C" fn md_abi_version() -> u32 {
    morse_bind::ABI_VERSION
}

/// Allocate `n` bytes (zeroed), e.g. for a pack file. Free with
/// `md_free_u8`. Null when memory cannot grow that far.
#[no_mangle]
pub extern "C" fn md_alloc_u8(n: usize) -> *mut u8 {
    alloc_zeroed(n)
}

/// # Safety
/// `ptr` must come from `md_alloc_u8(n)` with the same `n`.
#[no_mangle]
pub unsafe extern "C" fn md_free_u8(ptr: *mut u8, n: usize) {
    if !ptr.is_null() {
        drop(Vec::from_raw_parts(ptr, n, n));
    }
}

/// Load a language pack (`.mpk` bytes). Returns its registry index, or -1
/// if the bytes are not a valid pack (reason: `md_last_error`). The pack's
/// id can then be named in `md_set_packs`. Loading the same pack again
/// returns the same index and takes no memory.
/// # Safety
/// `ptr` points to `n` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn md_pack_load(ptr: *const u8, n: usize) -> i32 {
    if ptr.is_null() {
        return fail("pack bytes are null", -1);
    }
    let b = std::slice::from_raw_parts(ptr, n);
    match morse_bind::load_pack(b).and_then(|p| morse_decoder::find_pack(&p.id).ok_or_else(|| "pack not registered".to_string())) {
        Ok(i) => {
            ok();
            i as i32
        }
        Err(e) => fail(e, -1),
    }
}

/// Load a language pack (`.mpk` bytes): its info JSON
/// `{"id","name","lang","table"}` goes to the global output, and the
/// length is returned (> 0); or minus the length of an error message there.
/// # Safety
/// `ptr` points to `n` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn md_load_pack(ptr: *const u8, n: usize) -> isize {
    if ptr.is_null() {
        return -(set_out(fail("pack bytes are null", "pack bytes are null".to_string())) as isize);
    }
    match morse_bind::load_pack(std::slice::from_raw_parts(ptr, n)) {
        Ok(p) => {
            ok();
            set_out(morse_bind::to_json(&p)) as isize
        }
        Err(e) => -(set_out(fail(e.clone(), e)) as isize),
    }
}

/// Set the active packs for later `md_decode` calls and new handles:
/// comma-separated ids (UTF-8, e.g. `en,ru`); empty restores the default
/// (built-in ITU Latin + English). Returns 0, -1 if an id is not loaded,
/// -2 if the bytes are not UTF-8 (the active packs then stay as they were;
/// reason: `md_last_error`).
/// # Safety
/// `ptr` points to `n` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn md_set_packs(ptr: *const u8, n: usize) -> i32 {
    let s = if ptr.is_null() {
        ""
    } else {
        match std::str::from_utf8(std::slice::from_raw_parts(ptr, n)) {
            Ok(s) => s,
            Err(_) => return fail("pack list is not valid UTF-8", -2),
        }
    };
    let ids: Vec<&str> = s.split(',').map(str::trim).filter(|x| !x.is_empty()).collect();
    match ActivePacks::from_ids(&ids) {
        Ok(a) => {
            PACKS.with(|p| *p.borrow_mut() = a);
            ok();
            0
        }
        Err(e) => fail(e, -1),
    }
}

/// `Err` (recorded for `md_last_error`) unless `sr` is supported.
fn rate_ok(sr: u32) -> bool {
    match check_sample_rate(sr) {
        Ok(()) => true,
        Err(e) => fail(e, false),
    }
}

fn set_out(s: String) -> usize {
    OUT.with(|o| {
        *o.borrow_mut() = s;
        o.borrow().len()
    })
}

/// Allocate `n` f32 samples (zeroed). Free with `md_free(ptr, n)`. Null
/// when memory cannot grow that far.
#[no_mangle]
pub extern "C" fn md_alloc(n: usize) -> *mut f32 {
    alloc_zeroed(n)
}

/// # Safety
/// `ptr` must come from `md_alloc(n)` with the same `n`.
#[no_mangle]
pub unsafe extern "C" fn md_free(ptr: *mut f32, n: usize) {
    if !ptr.is_null() {
        drop(Vec::from_raw_parts(ptr, n, n));
    }
}

/// Stream decoder with the default settings and the active packs. Null
/// for a sample rate outside 1000..=384000 Hz (`md_last_error`).
#[no_mangle]
pub extern "C" fn md_new(sr: u32) -> *mut Handle {
    if !rate_ok(sr) {
        return std::ptr::null_mut();
    }
    ok();
    Box::into_raw(Box::new(Handle { dec: StreamDecoder::new(sr, stream_config()), out: String::new() }))
}

/// A stream decoder fixed to one carrier (band view, one per station).
/// `hop_s` is the analysis interval and `history_s` the re-decoded window;
/// 0 keeps the defaults (0.05 s, 30 s). Analysis cost grows with both
/// `history_s / hop_s`, so a band view with many channels shortens them.
/// Null when the rate, the carrier (0 < f < Nyquist) or the times are out
/// of range (`md_last_error`).
#[no_mangle]
pub extern "C" fn md_new_pinned(sr: u32, freq_hz: f32, hop_s: f32, history_s: f32) -> *mut Handle {
    if !rate_ok(sr) {
        return std::ptr::null_mut();
    }
    if let Err(e) = check_carrier("freq_hz", freq_hz, sr) {
        return fail(e, std::ptr::null_mut());
    }
    let mut cfg = stream_config();
    if hop_s > 0.0 {
        cfg.analysis_hop_s = hop_s as f64;
    }
    if history_s > 0.0 {
        cfg.history_s = history_s as f64;
    }
    if let Err(e) = cfg.validate() {
        return fail(e, std::ptr::null_mut());
    }
    ok();
    Box::into_raw(Box::new(Handle { dec: StreamDecoder::pinned(sr, cfg, freq_hz), out: String::new() }))
}

/// # Safety
/// `h` must come from `md_new` and not be used afterwards.
#[no_mangle]
pub unsafe extern "C" fn md_drop(h: *mut Handle) {
    if !h.is_null() {
        drop(Box::from_raw(h));
    }
}

/// # Safety
/// `h` from `md_new`; `ptr` points to `n` readable f32.
#[no_mangle]
pub unsafe extern "C" fn md_push(h: *mut Handle, ptr: *const f32, n: usize) {
    if let (Some(h), false) = (h.as_mut(), ptr.is_null()) {
        h.dec.push(std::slice::from_raw_parts(ptr, n));
    }
}

/// Events since the last poll as a JSON array; returns its byte length.
/// # Safety
/// `h` from `md_new`.
#[no_mangle]
pub unsafe extern "C" fn md_poll(h: *mut Handle) -> usize {
    let Some(h) = h.as_mut() else { return 0 };
    h.out = serde_json::to_string(&h.dec.poll()).unwrap_or_else(|_| "[]".into());
    h.out.len()
}

/// Finalise everything (stream time continues); JSON array of events.
/// # Safety
/// `h` from `md_new`.
#[no_mangle]
pub unsafe extern "C" fn md_flush(h: *mut Handle) -> usize {
    let Some(h) = h.as_mut() else { return 0 };
    h.out = serde_json::to_string(&h.dec.flush()).unwrap_or_else(|_| "[]".into());
    h.out.len()
}

/// Pointer to the handle's last JSON output.
/// # Safety
/// `h` from `md_new`.
#[no_mangle]
pub unsafe extern "C" fn md_out_ptr(h: *const Handle) -> *const u8 {
    h.as_ref().map_or(std::ptr::null(), |h| h.out.as_ptr())
}

/// Batch-decode `n` samples at `sr`; the `DecodeResult` JSON goes to the
/// global output (`md_global_ptr`). Returns its byte length. A sample rate
/// outside 1000..=384000 Hz gives an empty `no_signal` result with an
/// `"error"` field (and `md_last_error`).
/// # Safety
/// `ptr` points to `n` readable f32.
#[no_mangle]
pub unsafe extern "C" fn md_decode(ptr: *const f32, n: usize, sr: u32) -> usize {
    if !rate_ok(sr) {
        return set_out(error_json(&morse_decoder::DecodeResult::no_signal(None)));
    }
    ok();
    let samples = if ptr.is_null() { vec![] } else { std::slice::from_raw_parts(ptr, n).to_vec() };
    let r = decode_pcm(&Pcm { sr, samples }, &decoder_config());
    set_out(serde_json::to_string(&r).unwrap_or_default())
}

/// `v` as JSON with the last error added as `"error"`.
fn error_json<T: serde::Serialize>(v: &T) -> String {
    let mut j = serde_json::to_value(v).unwrap_or(serde_json::Value::Null);
    if let Some(o) = j.as_object_mut() {
        o.insert("error".into(), LAST_ERR.with(|e| e.borrow().clone()).into());
    }
    j.to_string()
}

/// Length of the handle's last output (`md_out_ptr`).
/// # Safety
/// `h` from `md_new` (or another constructor), not dropped.
#[no_mangle]
pub unsafe extern "C" fn md_out_len(h: *const Handle) -> usize {
    h.as_ref().map_or(0, |h| h.out.len())
}

#[no_mangle]
pub extern "C" fn md_global_ptr() -> *const u8 {
    OUT.with(|o| o.borrow().as_ptr())
}

// ---- Config-aware API (M8, used by bindings/wasm). Additive: the exports
// above keep their signatures for web/light and web/band-live.

/// Length of the global output (`md_global_ptr`).
#[no_mangle]
pub extern "C" fn md_global_len() -> usize {
    OUT.with(|o| o.borrow().len())
}

/// Library version into the global output; returns its length.
#[no_mangle]
pub extern "C" fn md_version() -> usize {
    set_out(morse_bind::VERSION.to_string())
}

/// Default configuration JSON into the global output; returns its length.
#[no_mangle]
pub extern "C" fn md_default_config() -> usize {
    set_out(morse_bind::default_config_json())
}

/// Allocate `n` bytes (for config JSON). Free with `md_free_bytes(ptr, n)`.
#[no_mangle]
pub extern "C" fn md_alloc_bytes(n: usize) -> *mut u8 {
    let mut v = vec![0u8; n];
    let p = v.as_mut_ptr();
    std::mem::forget(v);
    p
}

/// # Safety
/// `ptr` must come from `md_alloc_bytes(n)` with the same `n`.
#[no_mangle]
pub unsafe extern "C" fn md_free_bytes(ptr: *mut u8, n: usize) {
    if !ptr.is_null() {
        drop(Vec::from_raw_parts(ptr, n, n));
    }
}

/// # Safety
/// `ptr` is null (with `len == 0`) or points to `len` readable bytes.
unsafe fn cfg_str<'a>(ptr: *const u8, len: usize) -> Result<Option<&'a str>, String> {
    if ptr.is_null() || len == 0 {
        return Ok(None);
    }
    std::str::from_utf8(std::slice::from_raw_parts(ptr, len)).map(Some).map_err(|_| "config is not valid UTF-8".to_string())
}

/// Stream decoder from a JSON config (see `morse-bind`; `pin_hz` pins the
/// carrier). Null on error, with the message in the global output.
/// # Safety
/// `cfg_ptr` is null or points to `cfg_len` bytes of UTF-8.
#[no_mangle]
pub unsafe extern "C" fn md_new_cfg(sr: u32, cfg_ptr: *const u8, cfg_len: usize) -> *mut Handle {
    match cfg_str(cfg_ptr, cfg_len).and_then(|c| morse_bind::new_stream(sr, c)) {
        Ok(dec) => {
            ok();
            Box::into_raw(Box::new(Handle { dec, out: String::new() }))
        }
        Err(e) => {
            set_out(fail(e.clone(), e));
            std::ptr::null_mut()
        }
    }
}

/// Batch decode with a JSON config. Returns the result's length (> 0) in the
/// global output, or minus the length of an error message there.
/// # Safety
/// `ptr` points to `n` readable f32; `cfg_ptr` is null or `cfg_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn md_decode_cfg(ptr: *const f32, n: usize, sr: u32, cfg_ptr: *const u8, cfg_len: usize) -> isize {
    let samples = if ptr.is_null() { vec![] } else { std::slice::from_raw_parts(ptr, n).to_vec() };
    match cfg_str(cfg_ptr, cfg_len).and_then(|c| morse_bind::decode_samples(samples, sr, c)) {
        Ok(r) => {
            ok();
            set_out(morse_bind::to_json(&r)) as isize
        }
        Err(e) => -(set_out(fail(e.clone(), e)) as isize),
    }
}

/// Current text (final + provisional) into the handle's output; its length.
/// # Safety
/// `h` from `md_new` / `md_new_cfg`.
#[no_mangle]
pub unsafe extern "C" fn md_text(h: *mut Handle) -> usize {
    let Some(h) = h.as_mut() else { return 0 };
    h.out = h.dec.text();
    h.out.len()
}

// ---- Session state (M10). Additive: no existing export changes.

fn handle_or_error(r: Result<StreamDecoder, String>) -> *mut Handle {
    match r {
        Ok(dec) => {
            ok();
            Box::into_raw(Box::new(Handle { dec, out: String::new() }))
        }
        Err(e) => {
            set_out(fail(e.clone(), e));
            std::ptr::null_mut()
        }
    }
}

/// Stream decoder from a JSON config and manual priors (JSON object:
/// `wpm`, `carrier_hz`, `alphabet`, `packs`, `polarity`, `front_end`,
/// `weight`). Null on error, with the message in the global output.
/// # Safety
/// Each pointer is null or points to its length in UTF-8 bytes.
#[no_mangle]
pub unsafe extern "C" fn md_new_priors(sr: u32, cfg_ptr: *const u8, cfg_len: usize, pri_ptr: *const u8, pri_len: usize) -> *mut Handle {
    handle_or_error(cfg_str(cfg_ptr, cfg_len).and_then(|c| morse_bind::new_stream_with_priors(sr, c, cfg_str(pri_ptr, pri_len)?)))
}

/// Stream decoder resuming a JSON snapshot taken `elapsed_s` ago (< 0:
/// unknown, only the channel's own age counts; WebAssembly has no clock),
/// half-life `half_life_s` (<= 0: 600 s). Null on error (message in the
/// global output), e.g. a snapshot from a newer version.
/// # Safety
/// Each pointer is null or points to its length in UTF-8 bytes.
#[no_mangle]
pub unsafe extern "C" fn md_resume(sr: u32, cfg_ptr: *const u8, cfg_len: usize, snap_ptr: *const u8, snap_len: usize, elapsed_s: f64, half_life_s: f64) -> *mut Handle {
    handle_or_error(cfg_str(cfg_ptr, cfg_len).and_then(|c| {
        let snap = cfg_str(snap_ptr, snap_len)?.ok_or("snapshot is empty")?;
        morse_bind::resume_stream_at(sr, c, snap, (elapsed_s >= 0.0).then_some(elapsed_s), (half_life_s > 0.0).then_some(half_life_s))
    }))
}

/// Snapshot JSON (what the decoder has learned, no audio) into the
/// handle's output; returns its length. `include_text` 0 leaves the decoded
/// characters out; `now_ms` (Unix ms, e.g. `Date.now()`; <= 0: none) stamps it.
/// # Safety
/// `h` from `md_new` / `md_new_cfg` / `md_new_priors` / `md_resume`.
#[no_mangle]
pub unsafe extern "C" fn md_snapshot(h: *mut Handle, include_text: i32, now_ms: f64) -> usize {
    let Some(h) = h.as_mut() else { return 0 };
    h.out = morse_bind::snapshot_json_at(&h.dec, include_text != 0, (now_ms > 0.0).then_some(now_ms as u64));
    h.out.len()
}

/// Batch decode with a JSON config and manual priors. Returns the result's
/// length (> 0) in the global output, or minus the length of an error there.
/// # Safety
/// `ptr` points to `n` readable f32; the other pointers are null or point
/// to their length in bytes.
#[no_mangle]
pub unsafe extern "C" fn md_decode_priors(ptr: *const f32, n: usize, sr: u32, cfg_ptr: *const u8, cfg_len: usize, pri_ptr: *const u8, pri_len: usize) -> isize {
    let samples = if ptr.is_null() { vec![] } else { std::slice::from_raw_parts(ptr, n).to_vec() };
    match cfg_str(cfg_ptr, cfg_len).and_then(|c| morse_bind::decode_samples_with_priors(samples, sr, c, cfg_str(pri_ptr, pri_len)?)) {
        Ok(r) => {
            ok();
            set_out(morse_bind::to_json(&r)) as isize
        }
        Err(e) => -(set_out(fail(e.clone(), e)) as isize),
    }
}

/// Multi-channel batch decode with a JSON config: every carrier its
/// `channels` selects (default `"all"`), strongest first, as a JSON array
/// of `{"id","freq_hz","snr_db","freq_range_hz","result"}`. Returns its
/// length (> 0) in the global output, or minus the length of an error
/// message there.
/// # Safety
/// `ptr` points to `n` readable f32; `cfg_ptr` is null or `cfg_len` bytes.
#[no_mangle]
pub unsafe extern "C" fn md_decode_channels(ptr: *const f32, n: usize, sr: u32, cfg_ptr: *const u8, cfg_len: usize) -> isize {
    let samples = if ptr.is_null() { vec![] } else { std::slice::from_raw_parts(ptr, n).to_vec() };
    match cfg_str(cfg_ptr, cfg_len).and_then(|c| morse_bind::decode_channels(samples, sr, c)) {
        Ok(r) => {
            ok();
            set_out(morse_bind::to_json(&r)) as isize
        }
        Err(e) => -(set_out(fail(e.clone(), e)) as isize),
    }
}

/// Every loaded language pack, the built-in `en` first, as a JSON array of
/// `{"id","name","lang","table"}` in the global output; returns its length.
#[no_mangle]
pub extern "C" fn md_loaded_packs() -> usize {
    ok();
    set_out(morse_bind::to_json(&morse_bind::loaded_packs()))
}

/// Band scanner: a carrier search with forgetting, polled for every station.
pub struct Scanner {
    search: CarrierSearch,
    out: String,
}

/// `forget_s`: time constant of the averaged spectrum (a few seconds).
/// Null for a sample rate outside 1000..=384000 Hz (`md_last_error`).
#[no_mangle]
pub extern "C" fn md_scan_new(sr: u32, forget_s: f32) -> *mut Scanner {
    if !rate_ok(sr) {
        return std::ptr::null_mut();
    }
    ok();
    Box::into_raw(Box::new(Scanner { search: CarrierSearch::new(sr.max(1), Some(forget_s.max(0.1) as f64)), out: String::new() }))
}

/// # Safety
/// `h` from `md_scan_new`, not used afterwards.
#[no_mangle]
pub unsafe extern "C" fn md_scan_drop(h: *mut Scanner) {
    if !h.is_null() {
        drop(Box::from_raw(h));
    }
}

/// # Safety
/// `h` from `md_scan_new`; `ptr` points to `n` readable f32.
#[no_mangle]
pub unsafe extern "C" fn md_scan_push(h: *mut Scanner, ptr: *const f32, n: usize) {
    if let (Some(h), false) = (h.as_mut(), ptr.is_null()) {
        h.search.push(std::slice::from_raw_parts(ptr, n));
    }
}

/// Current carriers at least `min_peak_db` over the floor and `spacing_hz`
/// apart, strongest first: JSON `[{"freq_hz","peak_db","threshold_db"}]`.
/// Returns its byte length; read with `md_scan_out_ptr`.
/// # Safety
/// `h` from `md_scan_new`.
#[no_mangle]
pub unsafe extern "C" fn md_scan_peaks(h: *mut Scanner, min_peak_db: f32, spacing_hz: f32) -> usize {
    let Some(h) = h.as_mut() else { return 0 };
    let ps: Vec<String> = h
        .search
        .peaks(min_peak_db, spacing_hz)
        .iter()
        .map(|c| format!("{{\"freq_hz\":{:.1},\"peak_db\":{:.1},\"threshold_db\":{:.1}}}", c.freq_hz, c.peak_db, c.threshold_db))
        .collect();
    h.out = format!("[{}]", ps.join(","));
    h.out.len()
}

/// # Safety
/// `h` from `md_scan_new`.
#[no_mangle]
pub unsafe extern "C" fn md_scan_out_ptr(h: *const Scanner) -> *const u8 {
    h.as_ref().map_or(std::ptr::null(), |h| h.out.as_ptr())
}

/// Key timing of the strongest carrier in `n` samples at `sr`, as the decoder
/// detects it: JSON `{"carrier_hz","wpm","text","spans":[{"on","start_s","dur_s"}]}`
/// (spans contiguous from 0 s; `null` fields when no keying is found). Used to
/// replay a recording on a lamp. Global output (`md_global_ptr`).
/// # Safety
/// `ptr` points to `n` readable f32.
#[no_mangle]
pub unsafe extern "C" fn md_keying(ptr: *const f32, n: usize, sr: u32) -> usize {
    use morse_decoder::{analyse, baseband, classify, elements_to_text, find_carrier_with};
    let none = r#"{"carrier_hz":null,"wpm":null,"text":"","spans":[]}"#.to_string();
    if !rate_ok(sr) {
        return set_out(error_json(&serde_json::from_str::<serde_json::Value>(&none).unwrap_or_default()));
    }
    ok();
    let samples = if ptr.is_null() { vec![] } else { morse_decoder::clip_outliers(std::slice::from_raw_parts(ptr, n), sr).into_owned() };
    let pcm = Pcm { sr: sr.max(1), samples };
    let cfg = DecoderConfig::default();
    let Some(c) = find_carrier_with(&pcm, cfg.min_peak_db).filter(|c| c.present()) else { return set_out(none) };
    let Some(a) = analyse(&baseband(&pcm, c.freq_hz), &cfg, None, false) else { return set_out(none) };
    let (text, _) = elements_to_text(&classify(&a.events, &a.est));
    let spans: Vec<String> = a.events.iter().map(|e| format!(r#"{{"on":{},"start_s":{:.5},"dur_s":{:.5}}}"#, e.on, e.start_s, e.dur_s)).collect();
    set_out(format!(r#"{{"carrier_hz":{:.1},"wpm":{:.1},"text":{},"spans":[{}]}}"#, c.freq_hz, a.est.wpm, serde_json::to_string(&text).unwrap_or_default(), spans.join(",")))
}

// ---------------------------------------------------------------- live capture (M9)

/// Re-decode a window of `n` samples at `sr` that starts at host time `t0`
/// (seconds, the host's clock) with the batch pipeline; the window's end is
/// open (a character still being sent is left out) and a character cut by
/// its start is dropped. `hint_hz > 0`: the carrier the live decoder locked
/// on. Global output (`md_global_ptr`): JSON `{"ok","carrier_hz","wpm",
/// "misfit","tokens":[{"text","start_s","end_s"}]}` (token times on the
/// host clock, `" "` = word break). Returns its byte length.
/// # Safety
/// `ptr` points to `n` readable f32.
#[no_mangle]
pub unsafe extern "C" fn md_redecode(ptr: *const f32, n: usize, sr: u32, t0: f64, hint_hz: f32) -> usize {
    if !rate_ok(sr) {
        return set_out(error_json(&serde_json::json!({"ok": false, "tokens": []})));
    }
    ok();
    let samples = if ptr.is_null() { vec![] } else { std::slice::from_raw_parts(ptr, n).to_vec() };
    let pcm = Pcm { sr: sr.max(1), samples };
    let hint = (hint_hz > 0.0 && hint_hz < sr as f32 / 2.0).then_some(hint_hz);
    let v = match morse_decoder::live::redecode_window(&pcm, t0, hint, &decoder_config()) {
        Some(r) => serde_json::json!({
            "ok": true, "carrier_hz": r.carrier_hz, "wpm": r.wpm, "misfit": r.misfit,
            "tokens": r.tokens.iter().map(|t| serde_json::json!({"text": t.text, "start_s": t.start_s, "end_s": t.end_s})).collect::<Vec<_>>(),
        }),
        None => serde_json::json!({"ok": false, "tokens": []}),
    };
    set_out(v.to_string())
}

/// Look for a keyed light in `frames` grey frames of `w * h` bytes each
/// (concatenated, in memory from `md_alloc_u8`) at `fps`: the video front end over the window. Global
/// output: JSON `{"status","text","wpm","roi":[x,y,w,h]|null,"polarity"}`.
/// # Safety
/// `ptr` points to `w * h * frames` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn md_video_find(ptr: *const u8, w: usize, h: usize, frames: usize, fps: f32) -> usize {
    use morse_decoder::{decode_frames, VideoConfig};
    let none = r#"{"status":"no_signal","text":"","wpm":null,"roi":null,"polarity":null}"#;
    let Some((fsz, total)) = w.checked_mul(h).and_then(|f| Some((f, f.checked_mul(frames)?))) else {
        fail("frame size overflows", ());
        return set_out(error_json(&serde_json::from_str::<serde_json::Value>(none).unwrap_or_default()));
    };
    if ptr.is_null() || fsz == 0 || frames == 0 {
        return set_out(none.into());
    }
    ok();
    let data = std::slice::from_raw_parts(ptr, total);
    let vcfg = VideoConfig { grid_w: w, ..Default::default() };
    let d = decode_frames(data.chunks_exact(fsz), w, h, fps.max(1.0), &decoder_config(), &vcfg);
    let v = serde_json::json!({ "status": d.result.status, "text": d.result.text, "wpm": d.result.wpm, "roi": d.video.roi, "polarity": d.video.polarity });
    set_out(v.to_string())
}
