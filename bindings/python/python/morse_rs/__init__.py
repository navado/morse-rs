"""Morse code decoder with a Rust core.

Batch::

    import morse_rs
    r = morse_rs.decode_file("clip.wav")            # dict: text, raw, wpm, ...
    r = morse_rs.decode_pcm(samples, 8000, beam=16)  # numpy array or list

Streaming::

    d = morse_rs.StreamDecoder(8000)
    for chunk in chunks:
        for ev in d.push(chunk):
            ...                                      # partial / revise / final / meta
    d.flush()
    print(d.text)

Several stations at once::

    for ch in morse_rs.decode_channels(samples, 8000):   # every carrier, strongest first
        print(ch["freq_hz"], ch["result"]["text"])

Keyword arguments are decoder settings (see ``default_config()``): flat
decoder keys (``beam=16``, ``lm_weight=0.5``), stream keys
(``history_s=10``) or ``decoder={...}``. ``StreamDecoder`` also takes
``pin_hz`` to fix the decoder to one carrier. ``channels`` (``"all"``,
``"strongest"``, ``{"top_n": {...}}``) applies to ``decode_channels`` only;
``decode_pcm``, ``decode_file`` and ``StreamDecoder`` read one carrier and
raise ``MorseError`` for any value other than the default ``"all"``. Unknown keys and
out-of-range values raise ``MorseError`` (a ``ValueError``); unreadable
files raise ``OSError``. Sample rates: 1000..384000 Hz.

Language packs other than the built-in ``en`` are loaded from ``.mpk``
files (the repository's ``packs/``): ``load_pack("packs/ru.mpk")``, then
``decode_pcm(x, sr, packs=["en", "ru"])``.
"""

from __future__ import annotations

import json
import os
import sys
from array import array
from typing import Any, Dict, Iterable, List, Optional, Union

from . import _native

__all__ = [
    "__version__",
    "decode_channels",
    "decode_file",
    "decode_pcm",
    "default_config",
    "load_pack",
    "loaded_packs",
    "priors_from_snapshot",
    "MorseError",
    "Priors",
    "StreamDecoder",
]

__version__: str = _native.version()

MorseError = _native.MorseError
"""Invalid argument, config, priors, snapshot or pack, or an internal
decoder error. A subclass of ``ValueError``."""

_DTYPES = ("f32", "i16")

Samples = Union["numpy.ndarray", array, bytes, Iterable[float]]  # noqa: F821


def _json(what: str, value: Any) -> str:
    try:
        return json.dumps(value, allow_nan=False)
    except ValueError:
        raise MorseError(f"{what} must not contain NaN or infinite numbers") from None


def _config(config: Dict[str, Any]) -> Optional[str]:
    return _json("config", config) if config else None


def _sr(sr: Any) -> int:
    """A sample rate as an int for the native layer (range checked there)."""
    if isinstance(sr, bool) or not isinstance(sr, (int, float)) and not hasattr(sr, "__index__"):
        raise MorseError(f"sample rate must be an integer, not {type(sr).__name__}")
    if isinstance(sr, float) and not sr.is_integer():
        raise MorseError(f"sample rate must be a whole number of Hz, not {sr}")
    n = int(sr)
    if not 0 <= n <= 0xFFFFFFFF:
        raise MorseError(f"sample rate {n} Hz is out of range (1000..=384000 Hz)")
    return n


def _samples(x: Any, dtype: Optional[str] = None) -> "tuple[bytes, str]":
    """Mono samples as little-endian bytes plus their layout ("f32"/"i16").

    numpy integer arrays are scaled to [-1, 1) by their type's range.
    Raw ``bytes``/``bytearray``/``memoryview`` need ``dtype`` ("f32":
    little-endian float32, "i16": little-endian int16), except a
    memoryview whose format says it ("f" or "h").
    """
    if dtype is not None and dtype not in _DTYPES:
        raise MorseError(f"dtype must be one of {_DTYPES}, not {dtype!r}")
    if isinstance(x, (bytes, bytearray, memoryview)):
        if dtype is None and isinstance(x, memoryview):
            dtype = {"f": "f32", "<f": "f32", "h": "i16", "<h": "i16"}.get(x.format)
            if dtype is not None and sys.byteorder != "little":
                dtype = None
        if dtype is None:
            raise MorseError('raw bytes need dtype="f32" (little-endian float32) or dtype="i16" (little-endian int16)')
        return bytes(x), dtype
    if dtype is not None:
        raise MorseError("dtype applies to raw bytes only; arrays and lists carry their own type")
    np = sys.modules.get("numpy")
    if np is not None and isinstance(x, np.ndarray):
        if x.ndim != 1:
            raise MorseError("samples must be one-dimensional (mono)")
        if np.issubdtype(x.dtype, np.integer):
            scale = float(np.iinfo(x.dtype).max) + 1.0
            x = x.astype(np.float32) / np.float32(scale)
        return np.ascontiguousarray(x, dtype="<f4").tobytes(), "f32"
    a = x if isinstance(x, array) and x.typecode == "f" else array("f", x)
    if sys.byteorder != "little":
        a = array("f", a)
        a.byteswap()
    return a.tobytes(), "f32"


def default_config() -> Dict[str, Any]:
    """Default settings: stream keys, decoder keys under ``"decoder"``."""
    return json.loads(_native.default_config())


class Priors(dict):
    """Manual priors: what the caller already knows about the station.

    ``Priors(wpm=22, alphabet="cyrillic", carrier_hz=700)``. Keys:
    ``wpm``, ``carrier_hz``, ``alphabet`` (pack id, table id or script such
    as ``"cyrillic"``), ``packs``, ``codes``, ``polarity`` (``"bright"``/``"dark"``),
    ``front_end`` (``"tone"``/``"taps"``/``"video"``), ``weight`` (0..1).
    A plain dict works as well; unknown keys raise ``ValueError``.
    """

    def __init__(self, **kw: Any) -> None:
        super().__init__({k: v for k, v in kw.items() if v is not None})


def _priors(p: Optional[Dict[str, Any]]) -> Optional[str]:
    return None if p is None else _json("priors", dict(p))


def _snapshot(s: Union[str, bytes, Dict[str, Any]]) -> str:
    if isinstance(s, (bytes, bytearray)):
        return bytes(s).decode("utf-8")
    return s if isinstance(s, str) else _json("snapshot", s)


def decode_pcm(samples: Samples, sr: int, priors: Optional[Dict[str, Any]] = None, *, dtype: Optional[str] = None, **config: Any) -> Dict[str, Any]:
    """Decode mono PCM at ``sr`` Hz, optionally with ``priors``
    (``Priors`` or dict, e.g. from ``priors_from_snapshot``). Raw bytes
    need ``dtype`` (``"f32"`` or ``"i16"``, little endian).

    Returns ``{"text", "raw", "carrier_hz", "wpm", "snr_db",
    "timing_misfit", "status"}`` plus ``segments`` (alphabet per stretch,
    with several packs), ``tokens`` (recognised codes, with code packs)
    and ``warnings`` when they are not empty; status is ``ok``,
    ``no_signal`` or ``low_confidence``. One carrier, the strongest keyed
    one; see ``decode_channels`` for several.
    """
    b, dt = _samples(samples, dtype)
    return json.loads(_native.decode_pcm(b, _sr(sr), _config(config), _priors(priors), dt))


def decode_channels(samples: Samples, sr: int, *, dtype: Optional[str] = None, **config: Any) -> List[Dict[str, Any]]:
    """Multi-channel decode of mono PCM at ``sr`` Hz: every carrier that
    ``channels`` selects (``"all"``, the default; ``"strongest"``;
    ``{"top_n": {"n": 3, "min_snr_db": 6}}``), each decoded on its own.

    Returns a list, strongest first, of ``{"id", "freq_hz", "snr_db",
    "freq_range_hz", "result"}`` where ``result`` is as from
    ``decode_pcm``; empty when no carrier is found. Tone input only (no
    tap front end, no priors).
    """
    b, dt = _samples(samples, dtype)
    return json.loads(_native.decode_channels(b, _sr(sr), _config(config), dt))


def load_pack(pack: Union[bytes, bytearray, memoryview, str, "os.PathLike[str]"]) -> Dict[str, Any]:
    """Load a language pack: ``.mpk`` bytes or a path to one (the
    repository's ``packs/``; only ``en`` is built in). Returns
    ``{"id", "name", "lang", "table"}``; name the id in ``packs=[...]``.
    Loading the same pack again is free. Invalid bytes raise ``MorseError``."""
    if isinstance(pack, (bytes, bytearray, memoryview)):
        data = bytes(pack)
    else:
        with open(os.fspath(pack), "rb") as f:
            data = f.read()
    return json.loads(_native.load_pack(data))


def loaded_packs() -> List[Dict[str, Any]]:
    """Every loaded language pack, the built-in ``en`` first."""
    return json.loads(_native.loaded_packs())


def priors_from_snapshot(snapshot: Union[str, bytes, Dict[str, Any]], elapsed_s: Optional[float] = None, half_life_s: Optional[float] = None) -> Dict[str, Any]:
    """The priors a snapshot gives ``elapsed_s`` after it was taken (default:
    by the wall clock), weakened with half-life ``half_life_s`` (600 s)."""
    return json.loads(_native.priors_from_snapshot(_snapshot(snapshot), elapsed_s, half_life_s))


def decode_file(path: Union[str, "os.PathLike[str]"], **config: Any) -> Dict[str, Any]:
    """Decode a file: WAV audio (any channel count), or a ``.y4m`` video
    through the video front end (the name is kept for compatibility). Same
    result as ``decode_pcm``."""
    return json.loads(_native.decode_file(os.fspath(path), _config(config)))


class StreamDecoder:
    """Streaming decoder: push chunks of PCM, get events back.

    Events are dicts with a ``"kind"``:

    - ``partial``: ``seg, text, raw, start_s, end_s``: a new provisional segment;
    - ``revise``: ``seg, text, raw``: new text for a provisional segment (empty: removed);
    - ``final``: ``seg, text, raw``: the segment is final, append its text;
    - ``meta``: ``status, carrier_hz, wpm, snr_db``;
    - ``code``: ``token``: a final word recognised by the code packs.

    ``text`` gives what a host following these events shows.

    ``priors=Priors(wpm=22, alphabet="cyrillic")`` starts from what the
    caller knows; ``snapshot()`` returns what the decoder has learned (a
    versioned dict, no audio) and ``StreamDecoder.resume(sr, snapshot)``
    continues from it.
    """

    def __init__(self, sr: int, priors: Optional[Dict[str, Any]] = None, **config: Any) -> None:
        self.sr = _sr(sr)
        self._s = _native.Stream(self.sr, _config(config), _priors(priors))

    @classmethod
    def resume(cls, sr: int, snapshot: Union[str, bytes, Dict[str, Any]], half_life_s: Optional[float] = None, **config: Any) -> "StreamDecoder":
        """A decoder at ``sr`` Hz continuing from ``snapshot`` (dict or JSON);
        its beliefs fade with the time since it was taken (half-life
        ``half_life_s``, default 600 s). The sample rate comes first, as in
        ``StreamDecoder(sr)``; ``resume(sr=..., snapshot=...)`` works too. A
        snapshot from a newer library raises ``MorseError``."""
        if isinstance(sr, (str, bytes, bytearray, dict)):
            raise TypeError("StreamDecoder.resume(sr, snapshot): the sample rate comes first")
        d = cls.__new__(cls)
        d.sr = _sr(sr)
        d._s = _native.Stream.resume(d.sr, _snapshot(snapshot), _config(config), half_life_s)
        return d

    def snapshot(self, text_context: bool = True) -> Dict[str, Any]:
        """What the decoder has learned: carrier, speed, levels, alphabets
        (``text_context=False`` leaves the last decoded characters out)."""
        return json.loads(self._s.snapshot(text_context))

    def push(self, samples: Samples, *, dtype: Optional[str] = None) -> List[Dict[str, Any]]:
        """Feed samples (raw bytes need ``dtype``, see ``decode_pcm``);
        returns the events produced since the last call."""
        b, dt = _samples(samples, dtype)
        return json.loads(self._s.push(b, dt))

    def flush(self) -> List[Dict[str, Any]]:
        """End of input: finalise everything (stream time continues)."""
        return json.loads(self._s.flush())

    @property
    def text(self) -> str:
        """Final text followed by the provisional segments."""
        return self._s.text()

    def __repr__(self) -> str:
        return f"StreamDecoder(sr={self.sr})"
