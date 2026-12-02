"""Exercise the UniFFI layer through its generated Python bindings.

The Swift and Kotlin bindings are generated from the same library and
metadata, so this covers the interface (types, errors, objects) in CI without
phones. MORSE_UNIFFI_PY: directory with morse_uniffi.py and the cdylib
(scripts/build-bindings.sh uniffi). MORSE_FIXTURES: see bindings/core.
"""

import json
import os
import pathlib
import subprocess
import sys
from array import array

import pytest

ROOT = pathlib.Path(__file__).resolve().parents[3]
sys.path.insert(0, os.environ.get("MORSE_UNIFFI_PY", str(ROOT / "bindings/uniffi/out/python")))
morse_uniffi = pytest.importorskip("morse_uniffi")

TEXT = "PARIS CQ DE W1ABC K"
WARM_S, MAX_LATENCY_S, COLD_LATENCY_S = 3.0, 0.2, 3.0


@pytest.fixture(scope="session")
def fixtures(tmp_path_factory):
    env = os.environ.get("MORSE_FIXTURES")
    d = pathlib.Path(env) if env and (pathlib.Path(env) / "fixtures.json").exists() else None
    if d is None:
        d = tmp_path_factory.mktemp("fixtures")
        subprocess.run(["cargo", "run", "-q", "-p", "morse-bind", "--features", "fixtures", "--example", "fixtures", "--", str(d)], cwd=ROOT, check=True)
    items = json.loads((d / "fixtures.json").read_text())
    for f in items:
        f["wav_path"] = str(d / f["wav"])
        a = array("f")
        a.frombytes((d / f["f32"]).read_bytes())
        f["samples"] = a.tolist()
    return items


def test_version_and_defaults():
    assert morse_uniffi.version().count(".") == 2
    assert "decoder" in json.loads(morse_uniffi.default_config_json())


def test_decode(fixtures):
    for f in fixtures:
        r = morse_uniffi.decode_file(f["wav_path"], None)
        assert r.text == TEXT and r.status == "ok"
        assert abs(r.wpm - f["wpm"]) < 2
        assert json.loads(r.json)["text"] == TEXT
        r = morse_uniffi.decode_pcm(f["samples"], f["sr"], json.dumps({"beam": 16}))
        assert r.text == TEXT and r.raw[0] == ".--."


def test_errors():
    with pytest.raises(morse_uniffi.MorseError.Config):
        morse_uniffi.decode_pcm([0.0] * 10, 8000, '{"bogus": 1}')
    with pytest.raises(morse_uniffi.MorseError.Io):
        morse_uniffi.decode_file("/nonexistent.wav", None)
    with pytest.raises(morse_uniffi.MorseError.Config):
        morse_uniffi.StreamDecoder(8000, "[1]")


def test_stream_contract(fixtures):
    f = fixtures[0]
    d = morse_uniffi.StreamDecoder(f["sr"], json.dumps({"pin_hz": 700}))
    final, shown = "", {}
    x = f["samples"]
    evs = []
    for i in range(0, len(x), 4000):
        evs += d.push(x[i : i + 4000])
    evs += d.flush()
    for e in evs:
        if e.is_partial():
            shown[e.seg] = e.text
        elif e.is_revise():
            shown.pop(e.seg, None) if not e.text else shown.__setitem__(e.seg, e.text)
        elif e.is_final():
            shown.pop(e.seg, None)
            final += e.text
    assert final == TEXT == d.text() and not shown
    assert any(e.is_meta() for e in evs)


@pytest.mark.parametrize("idx", [0, 1, 2])
def test_stream_latency_within_200ms(fixtures, idx):
    f = fixtures[idx]
    x, sr = f["samples"], f["sr"]
    letters = TEXT.replace(" ", "")
    first = [None] * len(letters)
    d = morse_uniffi.StreamDecoder(sr, None)
    chunk = sr // 100
    for i in range(0, len(x), chunk):
        d.push(x[i : i + chunk])
        t = min(i + chunk, len(x)) / sr
        shown = d.text().replace(" ", "")
        for k in range(len(letters)):
            if first[k] is None and shown[: k + 1] == letters[: k + 1]:
                first[k] = t
    assert all(t is not None for t in first), first
    lat = [(t - e, e) for t, e in zip(first, f["gap_ends"])]
    warm = max(l for l, e in lat if e >= WARM_S)
    cold = max(l for l, e in lat if e < WARM_S)
    print(f"uniffi {f['name']}: warm max {warm * 1e3:.0f} ms, cold max {cold * 1e3:.0f} ms")
    assert warm <= MAX_LATENCY_S and cold <= COLD_LATENCY_S, lat


def test_session_state(fixtures):
    f = fixtures[0]
    d = morse_uniffi.StreamDecoder(f["sr"], None)
    d.push(f["samples"])
    d.flush()
    snap = d.snapshot(True)
    assert json.loads(snap)["version"] == 1
    r = morse_uniffi.StreamDecoder.resume(f["sr"], None, snap, None)
    r.push(f["samples"])
    r.flush()
    assert r.text() == TEXT
    p = morse_uniffi.priors_from_snapshot(snap, 0.0, None)
    assert morse_uniffi.decode_pcm_with_priors(f["samples"], f["sr"], None, p).text == TEXT
    m = morse_uniffi.StreamDecoder.with_priors(f["sr"], None, json.dumps({"wpm": f["wpm"], "carrier_hz": 700}))
    m.push(f["samples"])
    m.flush()
    assert m.text() == TEXT
    with pytest.raises(morse_uniffi.MorseError.Config):
        morse_uniffi.StreamDecoder.resume(f["sr"], None, '{"version": 9, "header": {}}', None)


RU_TEXT = "МЫ ВЫШЛИ ИЗ ДОМА РАНО УТРОМ И ПОШЛИ К РЕКЕ"
RU_CODES = {"А": ".-", "В": ".--", "Д": "-..", "Е": ".", "З": "--..", "И": "..", "К": "-.-", "Л": ".-..", "М": "--", "Н": "-.", "О": "---", "П": ".--.", "Р": ".-.", "Т": "-", "У": "..-", "Ш": "----", "Ы": "-.--"}


def render_ru(sr=8000, wpm=20):
    """Clean 700 Hz keying of RU_TEXT (ITU Cyrillic codes)."""
    import math

    u = round(1.2 / wpm * sr)
    key = [0] * (sr // 2)
    for w in RU_TEXT.split(" "):
        for ch in w:
            for el in RU_CODES[ch]:
                key += [1] * (u if el == "." else 3 * u) + [0] * u
            key += [0] * (2 * u)
        key += [0] * (4 * u)
    key += [0] * (sr // 2)
    return [0.5 * k * math.sin(2 * math.pi * 700 * i / sr) for i, k in enumerate(key)]


def test_load_pack_and_decode_russian():
    ru = (ROOT / "packs" / "ru.mpk").read_bytes()
    p = morse_uniffi.load_pack(ru)
    assert (p.id, p.lang) == ("ru", "ru")
    assert morse_uniffi.load_pack(ru) == p
    assert any(q.id == "ru" for q in morse_uniffi.loaded_packs())
    r = morse_uniffi.decode_pcm(render_ru(), 8000, json.dumps({"packs": ["ru"]}))
    assert r.text == RU_TEXT
    with pytest.raises(morse_uniffi.MorseError.Config):
        morse_uniffi.load_pack(bytes(37))


def test_ranges():
    for sr in (0, 100, 999, 384001):
        with pytest.raises(morse_uniffi.MorseError.Config, match="sample rate"):
            morse_uniffi.StreamDecoder(sr, None)
    with pytest.raises(morse_uniffi.MorseError.Config, match="out of range"):
        morse_uniffi.decode_pcm([0.0] * 10, 8000, '{"smooth_stages": 1000000000}')
    with pytest.raises(morse_uniffi.MorseError.Config, match="pin_hz"):
        morse_uniffi.StreamDecoder(8000, '{"pin_hz": 1e9}')


def test_decode_pcm_channels(fixtures):
    f = fixtures[0]
    chans = morse_uniffi.decode_pcm_channels(f["samples"], f["sr"], None)
    assert chans and abs(chans[0].freq_hz - 700) < 10 and chans[0].result.text == TEXT
    assert chans[0].freq_lo_hz <= chans[0].freq_hi_hz
    assert len(morse_uniffi.decode_pcm_channels(f["samples"], f["sr"], '{"channels": "strongest"}')) == 1
    with pytest.raises(morse_uniffi.MorseError.Config, match="decodePcmChannels"):
        morse_uniffi.decode_pcm(f["samples"], f["sr"], '{"channels": "strongest"}')
    with pytest.raises(morse_uniffi.MorseError.Config, match="stream"):
        morse_uniffi.StreamDecoder(f["sr"], '{"channels": "strongest"}')


def test_code_events_are_typed(fixtures):
    f = fixtures[0]
    d = morse_uniffi.StreamDecoder(f["sr"], json.dumps({"codes": ["ham"]}))
    x = f["samples"]
    evs = []
    for i in range(0, len(x), 800):
        evs += d.push(x[i : i + 800])
    evs += d.flush()
    toks = {e.token.text: e.token for e in evs if e.is_code()}
    assert toks["W1ABC"].kind == "callsign" and toks["W1ABC"].value == "United States", toks
    assert toks["CQ"].pack and toks["CQ"].meaning and toks["CQ"].end_s > toks["CQ"].start_s
    assert not any(e.is_other() for e in evs)
