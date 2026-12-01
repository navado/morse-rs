"""Synthetic fixtures from morse-synth (see bindings/core/src/fixtures.rs).

Set MORSE_FIXTURES to a directory made by
``cargo run -p morse-bind --features fixtures --example fixtures -- DIR``;
otherwise the fixtures are generated once per session with cargo.
"""

import json
import os
import pathlib
import subprocess

import pytest

ROOT = pathlib.Path(__file__).resolve().parents[3]


@pytest.fixture(scope="session")
def fixtures_dir(tmp_path_factory) -> pathlib.Path:
    env = os.environ.get("MORSE_FIXTURES")
    if env and (pathlib.Path(env) / "fixtures.json").exists():
        return pathlib.Path(env)
    out = tmp_path_factory.mktemp("fixtures")
    subprocess.run(
        ["cargo", "run", "-q", "-p", "morse-bind", "--features", "fixtures", "--example", "fixtures", "--", str(out)],
        cwd=ROOT,
        check=True,
    )
    return out


@pytest.fixture(scope="session")
def fixtures(fixtures_dir):
    items = json.loads((fixtures_dir / "fixtures.json").read_text())
    for f in items:
        f["wav_path"] = fixtures_dir / f["wav"]
        f["f32_path"] = fixtures_dir / f["f32"]
    return items
