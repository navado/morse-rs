# Python: `morse_rs`

PyO3 extension built with maturin; one abi3 wheel for CPython ≥ 3.9.
numpy is optional (used when you pass arrays).

## Install

```sh
pip install maturin
maturin build --release -m bindings/python/Cargo.toml -o target/wheels
pip install target/wheels/morse_rs-*.whl
# or, for development in a venv:
maturin develop -m bindings/python/Cargo.toml
```

## Use

```python
import morse_rs

r = morse_rs.decode_file("clip.wav")
print(r["text"], r["wpm"], r["status"])          # 'PARIS CQ', 20.1, 'ok'

r = morse_rs.decode_pcm(samples, 8000, beam=16)  # float or int16 numpy array, list
r = morse_rs.decode_pcm(raw, 8000, dtype="i16")  # raw bytes need dtype ("f32" or "i16")

d = morse_rs.StreamDecoder(48000, history_s=20)
for chunk in chunks:
    for ev in d.push(chunk):                     # partial / revise / final / meta dicts
        ...
    print(d.text)                                # final + provisional text
d.flush()

snap = d.snapshot()                              # what it learned (dict, no audio)
d2 = morse_rs.StreamDecoder.resume(48000, snap)  # sample rate first, as in StreamDecoder(sr)

morse_rs.load_pack("packs/ru.mpk")               # or bytes; only "en" is built in
r = morse_rs.decode_pcm(samples, 8000, packs=["en", "ru"])
```

Keyword arguments are decoder settings (`morse_rs.default_config()` lists
them): flat decoder keys, stream keys, `decoder={...}`, and `pin_hz` for a
stream fixed to one carrier. Unknown keys, out-of-range values (NaN
included), sample rates outside 1000..384000 Hz, bad snapshots and bad
packs raise `morse_rs.MorseError` (a `ValueError`); unreadable files raise
`OSError`. A panic inside the decoder is raised as `MorseError` too, and
the stream it happened in refuses further calls. Raw `bytes` are not
guessed: pass `dtype="f32"` or `dtype="i16"` (little endian). Decoding
releases the GIL. Types: `morse_rs/__init__.pyi` (no numpy needed).

Language packs are not bundled in the wheel: load the `.mpk` files you
need from the repository's `packs/` (or your own build) with `load_pack`.

## Tests

```sh
pip install pytest numpy
pytest bindings/python/tests     # MORSE_FIXTURES=DIR to reuse generated fixtures
```

## Cargo workspace

The crate is a workspace member, but it builds only a cdylib with
`extension-module` (no libpython link; `build.rs` adds the macOS
`-undefined dynamic_lookup` flag) and has no Rust test target, so
`cargo build/test/clippy --workspace` need no Python development files.
pyo3's build script still looks for a `python3` interpreter at build time.
