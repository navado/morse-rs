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

d = morse_rs.StreamDecoder(48000, history_s=20)
for chunk in chunks:
    for ev in d.push(chunk):                     # partial / revise / final / meta dicts
        ...
    print(d.text)                                # final + provisional text
d.flush()
```

Keyword arguments are decoder settings (`morse_rs.default_config()` lists
them): flat decoder keys, stream keys, `decoder={...}`, and `pin_hz` for a
stream fixed to one carrier. Unknown keys raise `ValueError`; unreadable
files raise `OSError`. Decoding releases the GIL. Types: `morse_rs/__init__.pyi`.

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
