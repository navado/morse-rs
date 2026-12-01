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

Keyword arguments are decoder settings (see ``default_config()``): flat
decoder keys (``beam=16``, ``lm_weight=0.5``, ``channels="strongest"``),
stream keys (``history_s=10``) or ``decoder={...}``. ``StreamDecoder`` also
takes ``pin_hz`` to fix the decoder to one carrier. Unknown keys raise
``ValueError``.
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
    "decode_file",
    "decode_pcm",
    "default_config",
    "StreamDecoder",
]

__version__: str = _native.version()

Samples = Union["numpy.ndarray", array, bytes, Iterable[float]]  # noqa: F821


def _config(config: Dict[str, Any]) -> Optional[str]:
    return json.dumps(config) if config else None


def _samples(x: Any) -> bytes:
    """Mono samples as little-endian float32 bytes.

    numpy integer arrays are scaled to [-1, 1) by their type's range.
    ``bytes`` are taken as little-endian float32 as they are.
    """
    if isinstance(x, (bytes, bytearray, memoryview)):
        return bytes(x)
    np = sys.modules.get("numpy")
    if np is not None and isinstance(x, np.ndarray):
        if x.ndim != 1:
            raise ValueError("samples must be one-dimensional (mono)")
        if np.issubdtype(x.dtype, np.integer):
            scale = float(np.iinfo(x.dtype).max) + 1.0
            x = x.astype(np.float32) / np.float32(scale)
        return np.ascontiguousarray(x, dtype="<f4").tobytes()
    a = x if isinstance(x, array) and x.typecode == "f" else array("f", x)
    if sys.byteorder != "little":
        a = array("f", a)
        a.byteswap()
    return a.tobytes()


def default_config() -> Dict[str, Any]:
    """Default settings: stream keys, decoder keys under ``"decoder"``."""
    return json.loads(_native.default_config())


def decode_pcm(samples: Samples, sr: int, **config: Any) -> Dict[str, Any]:
    """Decode mono PCM at ``sr`` Hz.

    Returns ``{"text", "raw", "carrier_hz", "wpm", "snr_db",
    "timing_misfit", "status"}``; status is ``ok``, ``no_signal`` or
    ``low_confidence``.
    """
    return json.loads(_native.decode_pcm(_samples(samples), int(sr), _config(config)))


def decode_file(path: Union[str, "os.PathLike[str]"], **config: Any) -> Dict[str, Any]:
    """Decode an audio file (WAV, any channel count). Same result as ``decode_pcm``."""
    return json.loads(_native.decode_file(os.fspath(path), _config(config)))


class StreamDecoder:
    """Streaming decoder: push chunks of PCM, get events back.

    Events are dicts with a ``"kind"``:

    - ``partial``: ``seg, text, raw, start_s, end_s``: a new provisional segment;
    - ``revise``: ``seg, text, raw``: new text for a provisional segment (empty: removed);
    - ``final``: ``seg, text, raw``: the segment is final, append its text;
    - ``meta``: ``status, carrier_hz, wpm, snr_db``.

    ``text`` gives what a host following these events shows.
    """

    def __init__(self, sr: int, **config: Any) -> None:
        self._s = _native.Stream(int(sr), _config(config))
        self.sr = int(sr)

    def push(self, samples: Samples) -> List[Dict[str, Any]]:
        """Feed samples; returns the events produced since the last call."""
        return json.loads(self._s.push(_samples(samples)))

    def flush(self) -> List[Dict[str, Any]]:
        """End of input: finalise everything (stream time continues)."""
        return json.loads(self._s.flush())

    @property
    def text(self) -> str:
        """Final text followed by the provisional segments."""
        return self._s.text()

    def __repr__(self) -> str:
        return f"StreamDecoder(sr={self.sr})"
