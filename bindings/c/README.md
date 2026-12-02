# C ABI (`morse-ffi`)

`libmorse` (static and shared) with the header `include/morse.h`, generated
by cbindgen from `src/lib.rs`.

Full reference (every function, ownership and error rules, threads,
panics, a complete example): [docs/api/c.md](../../docs/api/c.md). JSON
schemas of configs, results and events: [docs/api/json.md](../../docs/api/json.md).

## Build

```sh
cargo build --release -p morse-ffi        # target/release/libmorse.{a,dylib,so}
cbindgen --config bindings/c/cbindgen.toml --crate morse-ffi \
  --output bindings/c/include/morse.h bindings/c   # after changing the API
```

Link: `cc -I bindings/c/include app.c -L target/release -lmorse`. For the
static library on Linux add `-lpthread -ldl -lm`; on macOS nothing extra.
On macOS the dylib's install name is `@rpath/libmorse.dylib`: link with
`-Wl,-rpath,<dir>` (or put it next to the app's `@executable_path`).

Smaller library: `--profile mobile` (size-optimised, panics still caught).
Not `--profile lite`: that one aborts on panic and is for WebAssembly only.

`MORSE_ABI_VERSION` (header) and `morse_abi_version()` (library) give the
interface version; check they match when loading the library at run time.

## Quick start

```c
#include "morse.h"

/* batch: a WAV or .y4m file */
char *json = morse_decode_file("clip.wav", "{\"beam\":16}");
if (!json) fprintf(stderr, "%s\n", morse_last_error());
else { puts(json); morse_string_free(json); }

/* every station in the recording: [{"freq_hz", "snr_db", "result", ...}] */
char *chans = morse_decode_pcm_channels(samples, n, 8000, NULL);
if (chans) { puts(chans); morse_string_free(chans); }

/* streaming */
MorseStream *s = morse_stream_new(48000, NULL);          /* NULL: defaults */
morse_stream_push(s, samples, n);                       /* any chunk size */
char *events = morse_stream_poll(s);                    /* JSON array */
morse_string_free(events);
morse_string_free(morse_stream_flush(s));
morse_stream_free(s);
```

Every returned `char *` belongs to the caller (`morse_string_free`);
`NULL` / `-1` mean failure and `morse_last_error()` says why.

## Tests

`cargo test -p morse-ffi` compiles `examples/decode.c`, `tests/session.c`
and `tests/latency.c` with `cc` against the built library and runs them on
synthetic audio (batch, stream, sessions, errors, letters within 200 ms of
the letter gap).
