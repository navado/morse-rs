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
