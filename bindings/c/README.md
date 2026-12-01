# C ABI (`morse-ffi`)

`libmorse` (static and shared) with the header `include/morse.h`, generated
by cbindgen from `src/lib.rs`.

## Build

```sh
cargo build --release -p morse-ffi        # target/release/libmorse.{a,dylib,so}
cbindgen --config bindings/c/cbindgen.toml --crate morse-ffi \
  --output bindings/c/include/morse.h bindings/c   # after changing the API
```

Link: `cc -I bindings/c/include app.c -L target/release -lmorse`. For the
static library on Linux add `-lpthread -ldl -lm`; on macOS nothing extra.

## Use

```c
#include "morse.h"

/* batch */
char *json = morse_decode_file("clip.wav", "{\"beam\":16}");
if (!json) fprintf(stderr, "%s\n", morse_last_error());
else { puts(json); morse_string_free(json); }

/* streaming */
MorseStream *s = morse_stream_new(48000, NULL);          /* NULL: defaults */
morse_stream_push(s, samples, n);                       /* any chunk size */
char *events = morse_stream_poll(s);                    /* JSON array */
char *text = morse_stream_text(s);                      /* what to show now */
morse_string_free(events); morse_string_free(text);
morse_string_free(morse_stream_flush(s));
morse_stream_free(s);
```

Rules: strings returned as `char *` belong to the caller (`morse_string_free`);
`NULL` / `-1` mean failure and `morse_last_error()` (per thread) says why;
a `MorseStream` must not be used from two threads at once. Panics are caught
and reported as errors.

Batch result: `{"text","raw","carrier_hz","wpm","snr_db","timing_misfit","status"}`.
Stream events: `{"kind":"partial"|"revise"|"final"|"meta", ...}`; see the
comments in `morse.h` for the host contract.

## Tests

`cargo test -p morse-ffi` compiles `examples/decode.c` and `tests/latency.c`
with `cc` against the built library and runs them on synthetic audio (batch,
stream, errors, letters within 200 ms of the letter gap).
