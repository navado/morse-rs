//! Minimal C ABI over the decoder, usable from WebAssembly or any FFI host.
//!
//! Memory: the host allocates a float buffer with `md_alloc`, writes PCM into
//! it and passes the pointer. Text results (JSON, UTF-8) are kept inside the
//! handle (or a global for batch) and read via `md_out_ptr` / `md_out_len`
//! until the next call on the same handle.

use std::cell::RefCell;

use morse_decoder::{decode_pcm, register_pack, ActivePacks, CarrierSearch, DecoderConfig, Pack, Pcm, StreamConfig, StreamDecoder};

pub struct Handle {
    dec: StreamDecoder,
    out: String,
}

thread_local! {
    static OUT: RefCell<String> = const { RefCell::new(String::new()) };
    /// Packs active for decoders created from now on (`md_set_packs`).
    static PACKS: RefCell<ActivePacks> = RefCell::new(ActivePacks::default());
}

fn decoder_config() -> DecoderConfig {
    DecoderConfig { packs: PACKS.with(|p| *p.borrow()), ..Default::default() }
}

fn stream_config() -> StreamConfig {
    StreamConfig { decoder: decoder_config(), ..Default::default() }
}

/// Allocate `n` bytes (zeroed), e.g. for a pack file. Free with `md_free_u8`.
#[no_mangle]
pub extern "C" fn md_alloc_u8(n: usize) -> *mut u8 {
    let mut v = vec![0u8; n];
    let p = v.as_mut_ptr();
    std::mem::forget(v);
    p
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
/// if the bytes are not a valid pack. The pack's id can then be named in
/// `md_set_packs`.
/// # Safety
/// `ptr` points to `n` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn md_pack_load(ptr: *const u8, n: usize) -> i32 {
    if ptr.is_null() {
        return -1;
    }
    match Pack::from_bytes(std::slice::from_raw_parts(ptr, n)) {
        Ok(p) => register_pack(p) as i32,
        Err(_) => -1,
    }
}

/// Set the active packs for later `md_decode` calls and new handles:
/// comma-separated ids (UTF-8, e.g. `en,ru`); empty restores the default
/// (built-in ITU Latin + English). Returns 0, or -1 if an id is not loaded.
/// # Safety
/// `ptr` points to `n` readable bytes.
#[no_mangle]
pub unsafe extern "C" fn md_set_packs(ptr: *const u8, n: usize) -> i32 {
    let s = if ptr.is_null() { "" } else { std::str::from_utf8(std::slice::from_raw_parts(ptr, n)).unwrap_or("") };
    let ids: Vec<&str> = s.split(',').map(str::trim).filter(|x| !x.is_empty()).collect();
    match ActivePacks::from_ids(&ids) {
        Ok(a) => {
            PACKS.with(|p| *p.borrow_mut() = a);
            0
        }
        Err(_) => -1,
    }
}

fn set_out(s: String) -> usize {
    OUT.with(|o| {
        *o.borrow_mut() = s;
        o.borrow().len()
    })
}

/// Allocate `n` f32 samples (zeroed). Free with `md_free(ptr, n)`.
#[no_mangle]
pub extern "C" fn md_alloc(n: usize) -> *mut f32 {
    let mut v = vec![0.0f32; n];
    let p = v.as_mut_ptr();
    std::mem::forget(v);
    p
}

/// # Safety
/// `ptr` must come from `md_alloc(n)` with the same `n`.
#[no_mangle]
pub unsafe extern "C" fn md_free(ptr: *mut f32, n: usize) {
    if !ptr.is_null() {
        drop(Vec::from_raw_parts(ptr, n, n));
    }
}

#[no_mangle]
pub extern "C" fn md_new(sr: u32) -> *mut Handle {
    Box::into_raw(Box::new(Handle { dec: StreamDecoder::new(sr, stream_config()), out: String::new() }))
}

/// A stream decoder fixed to one carrier (band view, one per station).
/// `hop_s` is the analysis interval and `history_s` the re-decoded window;
/// 0 keeps the defaults (0.05 s, 30 s). Analysis cost grows with both
/// `history_s / hop_s`, so a band view with many channels shortens them.
#[no_mangle]
pub extern "C" fn md_new_pinned(sr: u32, freq_hz: f32, hop_s: f32, history_s: f32) -> *mut Handle {
    let mut cfg = stream_config();
    if hop_s > 0.0 {
        cfg.analysis_hop_s = hop_s as f64;
    }
    if history_s > 0.0 {
        cfg.history_s = history_s as f64;
    }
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
/// global output (`md_global_ptr`). Returns its byte length.
/// # Safety
/// `ptr` points to `n` readable f32.
#[no_mangle]
pub unsafe extern "C" fn md_decode(ptr: *const f32, n: usize, sr: u32) -> usize {
    let samples = if ptr.is_null() { vec![] } else { std::slice::from_raw_parts(ptr, n).to_vec() };
    let r = decode_pcm(&Pcm { sr, samples }, &decoder_config());
    set_out(serde_json::to_string(&r).unwrap_or_default())
}

#[no_mangle]
pub extern "C" fn md_global_ptr() -> *const u8 {
    OUT.with(|o| o.borrow().as_ptr())
}

// ---- Config-aware API (M8, used by bindings/wasm). Additive: the exports
// above keep their signatures for tools/light and tools/band-live.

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
        Ok(dec) => Box::into_raw(Box::new(Handle { dec, out: String::new() })),
        Err(e) => {
            set_out(e);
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
        Ok(r) => set_out(morse_bind::to_json(&r)) as isize,
        Err(e) => -(set_out(e) as isize),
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
        Ok(dec) => Box::into_raw(Box::new(Handle { dec, out: String::new() })),
        Err(e) => {
            set_out(e);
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
        Ok(r) => set_out(morse_bind::to_json(&r)) as isize,
        Err(e) => -(set_out(e) as isize),
    }
}

/// Band scanner: a carrier search with forgetting, polled for every station.
pub struct Scanner {
    search: CarrierSearch,
    out: String,
}

/// `forget_s`: time constant of the averaged spectrum (a few seconds).
#[no_mangle]
pub extern "C" fn md_scan_new(sr: u32, forget_s: f32) -> *mut Scanner {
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
    let samples = if ptr.is_null() { vec![] } else { std::slice::from_raw_parts(ptr, n).to_vec() };
    let pcm = Pcm { sr: sr.max(1), samples };
    let cfg = DecoderConfig::default();
    let none = r#"{"carrier_hz":null,"wpm":null,"text":"","spans":[]}"#.to_string();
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
    let samples = if ptr.is_null() { vec![] } else { std::slice::from_raw_parts(ptr, n).to_vec() };
    let pcm = Pcm { sr: sr.max(1), samples };
    let hint = (hint_hz > 0.0).then_some(hint_hz);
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
    let fsz = w * h;
    if ptr.is_null() || fsz == 0 || frames == 0 {
        return set_out(r#"{"status":"no_signal","text":"","wpm":null,"roi":null,"polarity":null}"#.into());
    }
    let data = std::slice::from_raw_parts(ptr, fsz * frames);
    let vcfg = VideoConfig { grid_w: w, ..Default::default() };
    let d = decode_frames(data.chunks_exact(fsz), w, h, fps.max(1.0), &decoder_config(), &vcfg);
    let v = serde_json::json!({ "status": d.result.status, "text": d.result.text, "wpm": d.result.wpm, "roi": d.video.roi, "polarity": d.video.polarity });
    set_out(v.to_string())
}
