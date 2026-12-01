from array import array

import numpy as np
import pytest

import morse_rs

TEXT = "PARIS CQ DE W1ABC K"
# Same rule as morse-decoder/tests/stream_latency.rs and the C/WASM tests.
WARM_S, MAX_LATENCY_S, COLD_LATENCY_S = 3.0, 0.2, 3.0


def load(f):
    return np.fromfile(f["f32_path"], dtype="<f4")


def test_version_and_defaults():
    assert morse_rs.__version__.count(".") == 2
    cfg = morse_rs.default_config()
    assert "decoder" in cfg and "beam" in cfg["decoder"] and "history_s" in cfg


def test_decode_file(fixtures):
    for f in fixtures:
        r = morse_rs.decode_file(f["wav_path"])
        assert r["text"] == TEXT, f["name"]
        assert r["status"] == "ok"
        assert abs(r["carrier_hz"] - 700) < 10
        assert abs(r["wpm"] - f["wpm"]) < 2
        assert r["raw"][:2] == [".--.", ".-"]


def test_decode_pcm_numpy_list_int16(fixtures):
    f = fixtures[0]
    x = load(f)
    assert morse_rs.decode_pcm(x, f["sr"])["text"] == TEXT
    assert morse_rs.decode_pcm(x.astype(np.float64), f["sr"])["text"] == TEXT
    assert morse_rs.decode_pcm((x * 32767).astype(np.int16), f["sr"])["text"] == TEXT
    assert morse_rs.decode_pcm(x.tolist(), f["sr"])["text"] == TEXT
    assert morse_rs.decode_pcm(array("f", x.tolist()), f["sr"])["text"] == TEXT


def test_silence_and_config(fixtures):
    r = morse_rs.decode_pcm(np.zeros(8000, dtype=np.float32), 8000)
    assert r["status"] == "no_signal" and r["text"] == ""
    f = fixtures[0]
    r = morse_rs.decode_pcm(load(f), f["sr"], beam=8, lm_weight=0.0, channels="strongest", decoder={"refine_passes": 2})
    assert r["text"] == TEXT


def test_errors(fixtures):
    with pytest.raises(ValueError, match="bogus"):
        morse_rs.decode_pcm([0.0] * 100, 8000, bogus=1)
    with pytest.raises(ValueError, match="invalid config"):
        morse_rs.decode_pcm([0.0] * 100, 8000, beam="wide")
    with pytest.raises(ValueError):
        morse_rs.decode_pcm([0.0] * 100, 0)
    with pytest.raises(ValueError):
        morse_rs.decode_pcm(np.zeros((2, 10), dtype=np.float32), 8000)
    with pytest.raises(OSError):
        morse_rs.decode_file("/nonexistent/clip.wav")
    with pytest.raises(ValueError, match="bogus"):
        morse_rs.StreamDecoder(8000, bogus=True)


def apply(events, final, shown):
    """Host contract: final text plus provisional segments in seg order."""
    for e in events:
        if e["kind"] == "partial":
            shown[e["seg"]] = e["text"]
        elif e["kind"] == "revise":
            if e["text"]:
                shown[e["seg"]] = e["text"]
            else:
                shown.pop(e["seg"], None)
        elif e["kind"] == "final":
            shown.pop(e["seg"], None)
            final += e["text"]
    return final


def test_stream_events_follow_contract(fixtures):
    f = fixtures[0]
    x = load(f)
    d = morse_rs.StreamDecoder(f["sr"])
    final, shown, kinds = "", {}, set()
    for i in range(0, len(x), 1234):  # odd chunk size on purpose
        ev = d.push(x[i : i + 1234])
        kinds |= {e["kind"] for e in ev}
        final = apply(ev, final, shown)
        assert final + "".join(shown[k] for k in sorted(shown)) == d.text
    ev = d.flush()
    kinds |= {e["kind"] for e in ev}
    final = apply(ev, final, shown)
    assert not shown and final == TEXT == d.text
    assert {"partial", "final", "meta"} <= kinds


def test_stream_pinned_and_options(fixtures):
    f = fixtures[0]
    d = morse_rs.StreamDecoder(f["sr"], pin_hz=700, history_s=15, beam=16)
    d.push(load(f))
    d.flush()
    assert d.text == TEXT


@pytest.mark.parametrize("idx", [0, 1, 2])
def test_stream_latency_within_200ms(fixtures, idx):
    f = fixtures[idx]
    x = load(f)
    sr = f["sr"]
    letters = TEXT.replace(" ", "")
    first = [None] * len(letters)
    d = morse_rs.StreamDecoder(sr)
    chunk = sr // 100  # 10 ms
    for i in range(0, len(x), chunk):
        d.push(x[i : i + chunk])
        t = min(i + chunk, len(x)) / sr
        shown = d.text.replace(" ", "")
        for k in range(len(letters)):
            if first[k] is None and shown[: k + 1] == letters[: k + 1]:
                first[k] = t
    assert all(t is not None for t in first), first
    lat = [(t - e, e) for t, e in zip(first, f["gap_ends"])]
    warm = max(l for l, e in lat if e >= WARM_S)
    cold = max(l for l, e in lat if e < WARM_S)
    print(f"python {f['name']}: warm max {warm * 1e3:.0f} ms, cold max {cold * 1e3:.0f} ms")
    assert warm <= MAX_LATENCY_S, lat
    assert cold <= COLD_LATENCY_S, lat


def test_session_snapshot_resume_priors(fixtures):
    f = fixtures[0]
    x, sr = load(f), f["sr"]
    d = morse_rs.StreamDecoder(sr)
    d.push(x)
    d.flush()
    snap = d.snapshot()
    assert snap["version"] == 1
    ch = snap["channels"][0]
    assert abs(ch["carrier_hz"] - 700) < 10 and abs(ch["timing"]["wpm"] - f["wpm"]) < 2
    assert snap["text_context"].endswith("W1ABC K")
    assert "text_context" not in d.snapshot(text_context=False)
    r = morse_rs.StreamDecoder.resume(snap, sr, half_life_s=300)
    r.push(x)
    r.flush()
    assert r.text == TEXT
    p = morse_rs.priors_from_snapshot(snap, elapsed_s=0)
    assert abs(p["wpm"] - f["wpm"]) < 2 and p["front_end"] == "tone"
    assert morse_rs.decode_pcm(x, sr, priors=p)["text"] == TEXT
    m = morse_rs.StreamDecoder(sr, priors=morse_rs.Priors(wpm=f["wpm"], carrier_hz=700, alphabet="latin"), beam=16)
    m.push(x)
    m.flush()
    assert m.text == TEXT
    with pytest.raises(ValueError, match="newer"):
        morse_rs.StreamDecoder.resume({"version": 99, "header": {}}, sr)
    with pytest.raises(ValueError, match="speed"):
        morse_rs.StreamDecoder(sr, priors={"speed": 20})


def test_code_packs_pass_through(fixtures):
    f = fixtures[0]
    r = morse_rs.decode_pcm(load(f), f["sr"], codes=["ham-q", "ham-abbr", "callsign"], code_weight=2.0)
    assert r["text"] == TEXT
    toks = {t["text"]: t for t in r["tokens"]}
    assert toks["W1ABC"]["kind"] == "callsign" and toks["W1ABC"]["value"] == "United States"
    assert toks["CQ"]["pack"] == "ham-abbr" and toks["K"]["kind"] == "procedure"
    assert "tokens" not in morse_rs.decode_pcm(load(f), f["sr"])
    with pytest.raises(ValueError, match="nope"):
        morse_rs.decode_pcm(load(f), f["sr"], codes=["nope"])
