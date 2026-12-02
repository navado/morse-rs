# API reference

morse-rs decodes Morse code from audio: a keyed tone, and in batch mode
also key clicks recorded by a microphone and a keyed light in a `.y4m`
video file. The decoder is one Rust library; every
other language reaches it through a thin binding that shares the same
JSON configuration, results and events.

| Page | Interface | Use it for |
|---|---|---|
| [rust.md](rust.md) | crate `morse-decoder` (plus `morse-core`, `morse-synth` to make test audio) | Rust programs; the full API including video, key clicks, multi-channel and the live capture session |
| [c.md](c.md) | `libmorse` + `bindings/c/include/morse.h` | C, C++, and any language with a C FFI (Go, Zig, C#, ...) |
| [python.md](python.md) | package `morse_rs` (abi3 wheel) | Python 3.9+, numpy optional |
| [javascript.md](javascript.md) | `bindings/wasm/morse.js` + `morse.wasm` | browsers, Node 18+, AudioWorklets |
| [jvm.md](jvm.md) | `rs.morse.MorseRs`, `rs.morse.MorseStream` (jar) | Kotlin and Java on the JVM |
| [swift.md](swift.md) | UniFFI bindings (`morse_uniffi`) | Swift on iOS and macOS; Kotlin on Android |
| [json.md](json.md) | shared JSON schemas | the reference for every configuration key, priors, results, events and snapshots |
| [../cli.md](../cli.md) | `morse` command line | files, pipes, microphone; not repeated here |

## Concepts shared by every interface

**Input.** Mono PCM, 32-bit float (nominally -1 to 1) or, where the
binding offers it, 16-bit integer, at any sample rate from 1000 to
384000 Hz. Other rates are errors. NaN and infinite samples count as 0
and single huge outliers are clipped. Stereo files are mixed to mono when
read from a WAV file. The carrier may be anywhere from 150 Hz to 0.45 of
the sample rate; keying from 5 to 60 WPM is supported (outside that range
the result carries a warning and `low_confidence`).

**Batch or stream.** A *batch* decode takes a whole recording and returns
one result (`text`, `wpm`, `carrier_hz`, `snr_db`, `status`, ...). It is
the most accurate mode: it sees the whole clip, uses a small neural
detector and also handles key clicks. It reads one carrier, the strongest
keyed one; the *multi-channel* batch decode (`decode_channels` and its
equivalents) returns one result per carrier for a recording with several
stations. A *stream* decoder takes audio in
chunks of any size as it arrives and returns events. Work happens inside
`push` on a fixed grid of stream time (50 ms by default), so results do not depend on
chunk sizes or on when you poll.

**Events.** Streams emit five kinds, in order (full schema in
[json.md](json.md#stream-events)):

| Kind | Meaning | Guarantee |
|---|---|---|
| `partial` | a new provisional segment (a character or a word space) with id `seg` | may still be revised or removed |
| `revise` | new text for provisional segment `seg` (empty: removed) | |
| `final` | segment `seg` is final: append its text | never changes again |
| `meta` | status, carrier (Hz), speed (WPM), SNR (dB) changed | |
| `code` | a final word recognised by the active code packs, with its meaning | only with `codes` |

Segment ids are unique and increase over the life of a stream. A host
keeps the final text and a map `seg -> text` of provisional segments, and
shows the final text followed by the provisional texts in id order; each
binding's `text` call returns exactly that. Characters appear as `partial`
within about 200 ms of their letter gap once the decoder has locked.
Nothing becomes final until the decoder trusts its lock: a stable speed
and, for the Morse check, about 30 to 40 marks of keying. After that a
character is final one complete word after it was keyed; `flush` makes
everything final. When exactly:
[json.md](json.md#host-contract-and-guarantees).

**Configuration.** A JSON object (a dict in Python, an object in JS, a
JSON string elsewhere) merged over the defaults: flat (`{"beam": 16}`) or
nested (`{"decoder": {"beam": 16}}`). Unknown keys and out-of-range values
are errors. In Rust the same settings are the `DecoderConfig` and
`StreamConfig` structs. Every key: [json.md](json.md#configuration).

**Language and code packs.** Only `en` (ITU Latin with an English +
amateur-radio prior) is built in. Other alphabets come as `.mpk` files
(`packs/` in the repository): load them once per process with
`load_pack`, then name them in the configuration (`{"packs": ["en",
"ru"]}`). Packs stay loaded for the life of the process; the registry
holds at most 1024 distinct packs. Code packs (Q codes, abbreviations,
call signs, contest exchanges, ...) are compiled in: `{"codes": ["ham"]}`.

**Sessions and priors.** A stream's `snapshot` is a small versioned JSON
object with what the decoder learned (carrier, speed, levels, alphabets),
not the audio. Store it; later `resume` a new stream from it and it starts
warm. Its beliefs fade with the time since the snapshot (half-life 600 s
by default). *Priors* are the same beliefs given by hand (`{"wpm": 22,
"carrier_hz": 700}`) or derived from a snapshot (`priors_from_snapshot`)
for a batch decode.

**Errors.** Invalid input (configuration, priors, snapshot, pack, sample
rate) is reported as an error value or exception, never a crash. Panics
inside the decoder are caught by the C, Python, UniFFI and JVM layers and
reported as internal errors; a stream whose call panicked is unusable
afterwards (every later call fails: free it and create a new one). In WebAssembly a panic traps
and the instance must be reloaded. Details per binding on each page.

**Threads.** One stream decoder must not be used from two threads at
once (UniFFI and JVM streams lock internally, so concurrent calls are
serialised). Different decoders are independent and can run in parallel.
Batch calls are reentrant. Pack loading uses a process-wide registry and
is thread-safe.

## Call sequences

### Batch decode

```mermaid
sequenceDiagram
    participant Host
    participant Decoder
    opt other alphabets
        Host->>Decoder: load_pack(bytes of ru.mpk)
        Decoder-->>Host: {id, name, lang, table}
    end
    Host->>Decoder: decode_pcm(samples, sample_rate, config)
    Decoder-->>Host: {text, raw, carrier_hz, wpm, snr_db, timing_misfit, status, ...}
```

### Streaming

```mermaid
sequenceDiagram
    participant Host
    participant Stream
    Host->>Stream: new stream(sample_rate, config)
    loop for every chunk (e.g. 20 ms)
        Host->>Stream: push(chunk)
        Stream-->>Host: events (partial / revise / final / meta / code)
        Note over Host: apply the events, show the text
    end
    Host->>Stream: flush()
    Stream-->>Host: remaining events (everything final)
    Host->>Stream: free / close
```

In C and Rust `push` and `poll` are separate calls (poll after each push);
Python, JS, UniFFI and JVM return the events from `push` directly. `flush`
ends the input: all provisional text becomes final and the model resets;
the stream may be used again afterwards (stream time continues).

### Session: snapshot, store, resume

```mermaid
sequenceDiagram
    participant Host
    participant S1 as Stream 1
    participant Store
    participant S2 as Stream 2
    Host->>S1: push ... flush
    Host->>S1: snapshot(text_context)
    S1-->>Host: snapshot JSON
    Host->>Store: save (string)
    Note over Host,Store: later, another process or device
    Store-->>Host: snapshot JSON
    Host->>S2: resume(sample_rate, config, snapshot, half_life_s)
    Host->>S2: push ... (locks at once on a fresh snapshot)
    opt batch decode of the same station
        Host->>Host: priors = priors_from_snapshot(snapshot)
        Host->>Host: decode_pcm_with_priors(samples, sample_rate, config, priors)
    end
```

### Pack loading

Load packs before creating the decoders that name them: a configuration
that names a pack which is not loaded is an error. Loading is per process
(per instance in WebAssembly), idempotent and permanent:

```
load_pack(ru.mpk) -> {"id":"ru",...}     once, at start-up
load_pack(ru.mpk) -> same info            free; no new memory
decode_pcm(x, sr, {"packs":["en","ru"]})  any number of times
new stream(sr, {"packs":["en","ru"]})
```
