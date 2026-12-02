from array import array

import numpy as np
import pytest

import morse_rs

ROOT = __import__("pathlib").Path(__file__).resolve().parents[3]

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
    r = morse_rs.decode_pcm(load(f), f["sr"], beam=8, lm_weight=0.0, channels="all", decoder={"refine_passes": 2})
    assert r["text"] == TEXT


def test_decode_channels(fixtures):
    f = fixtures[0]
    x = load(f)
    chans = morse_rs.decode_channels(x, f["sr"])
    assert len(chans) >= 1
    c = chans[0]
    assert c["id"] == 0 and abs(c["freq_hz"] - 700) < 10 and len(c["freq_range_hz"]) == 2
    assert c["result"]["text"] == TEXT and c["result"]["status"] == "ok"
    assert len(morse_rs.decode_channels(x, f["sr"], channels="strongest")) == 1
    assert len(morse_rs.decode_channels(x, f["sr"], channels={"top_n": {"n": 1, "min_snr_db": 6}})) == 1
    assert morse_rs.decode_channels(np.zeros(0, dtype=np.float32), 8000) == []
    with pytest.raises(morse_rs.MorseError, match="sample rate"):
        morse_rs.decode_channels(x, 100)
    # single-result calls and streams point at decode_channels
    with pytest.raises(morse_rs.MorseError, match="decode_channels"):
        morse_rs.decode_pcm(x, f["sr"], channels="strongest")
    with pytest.raises(morse_rs.MorseError, match="decode_channels"):
        morse_rs.decode_file(f["wav_path"], channels="strongest")
    with pytest.raises(morse_rs.MorseError, match="stream"):
        morse_rs.StreamDecoder(f["sr"], channels="strongest")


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
    r = morse_rs.StreamDecoder.resume(sr, snap, half_life_s=300)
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
        morse_rs.StreamDecoder.resume(sr, {"version": 99, "header": {}})
    with pytest.raises(TypeError, match="sample rate comes first"):
        morse_rs.StreamDecoder.resume(snap, sr)
    k = morse_rs.StreamDecoder.resume(snapshot=snap, sr=sr)
    assert k.sr == sr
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


RU_TEXT = "МЫ ВЫШЛИ ИЗ ДОМА РАНО УТРОМ И ПОШЛИ К РЕКЕ"
RU_CODES = {"А": ".-", "В": ".--", "Д": "-..", "Е": ".", "З": "--..", "И": "..", "К": "-.-", "Л": ".-..", "М": "--", "Н": "-.", "О": "---", "П": ".--.", "Р": ".-.", "Т": "-", "У": "..-", "Ш": "----", "Ы": "-.--"}


def render_ru(sr=8000, wpm=20):
    """Clean 700 Hz keying of RU_TEXT (ITU Cyrillic codes)."""
    u = round(1.2 / wpm * sr)
    key = [0] * (sr // 2)
    for w in RU_TEXT.split(" "):
        for ch in w:
            for el in RU_CODES[ch]:
                key += [1] * (u if el == "." else 3 * u) + [0] * u
            key += [0] * (2 * u)
        key += [0] * (4 * u)
    key += [0] * (sr // 2)
    k = np.array(key, dtype=np.float32)
    return (0.5 * k * np.sin(2 * np.pi * 700 * np.arange(len(k)) / sr)).astype(np.float32)


def test_load_pack_and_decode_russian(tmp_path):
    ru = ROOT / "packs" / "ru.mpk"
    info = morse_rs.load_pack(ru)
    assert (info["id"], info["lang"]) == ("ru", "ru")
    assert morse_rs.load_pack(ru.read_bytes()) == info
    assert morse_rs.loaded_packs()[0]["id"] == "en"
    assert any(p["id"] == "ru" for p in morse_rs.loaded_packs())
    assert morse_rs.decode_pcm(render_ru(), 8000, packs=["ru"])["text"] == RU_TEXT
    with pytest.raises(morse_rs.MorseError, match="invalid pack"):
        morse_rs.load_pack(bytes(37))
    with pytest.raises(OSError):
        morse_rs.load_pack(tmp_path / "missing.mpk")


def test_morse_error_and_ranges():
    assert issubclass(morse_rs.MorseError, ValueError)
    for sr in (0, 100, 999, 384001, -1, 2**40, 8000.5):
        with pytest.raises(morse_rs.MorseError, match="sample rate"):
            morse_rs.decode_pcm([0.0] * 10, sr)
    with pytest.raises(morse_rs.MorseError, match="sample rate"):
        morse_rs.StreamDecoder(100)
    with pytest.raises(morse_rs.MorseError, match="NaN"):
        morse_rs.decode_pcm([0.0] * 10, 8000, lm_weight=float("nan"))
    with pytest.raises(morse_rs.MorseError, match="out of range"):
        morse_rs.StreamDecoder(8000, analysis_hop_s=0)
    with pytest.raises(morse_rs.MorseError, match="out of range"):
        morse_rs.decode_pcm([0.0] * 10, 8000, smooth_stages=10**9)
    with pytest.raises(morse_rs.MorseError, match="pin_hz"):
        morse_rs.StreamDecoder(8000, pin_hz=1e9)
    with pytest.raises(morse_rs.MorseError, match="carrier_hz"):
        morse_rs.StreamDecoder(8000, priors=morse_rs.Priors(carrier_hz=-5))
    with pytest.raises(morse_rs.MorseError):
        morse_rs.decode_file(ROOT / "README.md")


def test_raw_bytes_need_a_dtype(fixtures):
    f = fixtures[0]
    x = load(f)
    with pytest.raises(morse_rs.MorseError, match="dtype"):
        morse_rs.decode_pcm(x.tobytes(), f["sr"])
    assert morse_rs.decode_pcm(x.astype("<f4").tobytes(), f["sr"], dtype="f32")["text"] == TEXT
    assert morse_rs.decode_pcm((x * 32767).astype("<i2").tobytes(), f["sr"], dtype="i16")["text"] == TEXT
    assert morse_rs.decode_pcm(memoryview(array("f", x.tolist())), f["sr"])["text"] == TEXT
    with pytest.raises(morse_rs.MorseError, match="dtype"):
        morse_rs.decode_pcm(x, f["sr"], dtype="f32")
    with pytest.raises(morse_rs.MorseError, match="dtype"):
        morse_rs.decode_pcm(b"\0\0", f["sr"], dtype="u8")
    d = morse_rs.StreamDecoder(f["sr"])
    d.push((x * 32767).astype("<i2").tobytes(), dtype="i16")
    d.flush()
    assert d.text == TEXT
