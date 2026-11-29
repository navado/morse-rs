//! Minimal C ABI over the decoder, usable from WebAssembly or any FFI host.
//!
//! Memory: the host allocates a float buffer with `md_alloc`, writes PCM into
//! it and passes the pointer. Text results (JSON, UTF-8) are kept inside the
//! handle (or a global for batch) and read via `md_out_ptr` / `md_out_len`
//! until the next call on the same handle.

use std::cell::RefCell;

use morse_decoder::{decode_pcm, DecoderConfig, Pcm, StreamConfig, StreamDecoder};

pub struct Handle {
    dec: StreamDecoder,
    out: String,
}

thread_local! {
    static OUT: RefCell<String> = const { RefCell::new(String::new()) };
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
    Box::into_raw(Box::new(Handle { dec: StreamDecoder::new(sr, StreamConfig::default()), out: String::new() }))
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
    let r = decode_pcm(&Pcm { sr, samples }, &DecoderConfig::default());
    set_out(serde_json::to_string(&r).unwrap_or_default())
}

#[no_mangle]
pub extern "C" fn md_global_ptr() -> *const u8 {
    OUT.with(|o| o.borrow().as_ptr())
}
