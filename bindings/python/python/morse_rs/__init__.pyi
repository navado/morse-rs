import os
from array import array
from typing import Any, Iterable, List, Literal, Optional, TypedDict, Union

import numpy as np
import numpy.typing as npt

__version__: str

Samples = Union[npt.NDArray[np.floating[Any]], npt.NDArray[np.integer[Any]], array, bytes, Iterable[float]]
Status = Literal["ok", "no_signal", "low_confidence"]

class DecodeResult(TypedDict):
    text: str
    raw: List[str]
    carrier_hz: Optional[float]
    wpm: Optional[float]
    snr_db: Optional[float]
    timing_misfit: Optional[float]
    status: Status

class PartialEvent(TypedDict):
    kind: Literal["partial"]
    seg: int
    text: str
    raw: str
    start_s: float
    end_s: float

class ReviseEvent(TypedDict):
    kind: Literal["revise"]
    seg: int
    text: str
    raw: str

class FinalEvent(TypedDict):
    kind: Literal["final"]
    seg: int
    text: str
    raw: str

class MetaEvent(TypedDict):
    kind: Literal["meta"]
    status: Status
    carrier_hz: Optional[float]
    wpm: Optional[float]
    snr_db: Optional[float]

StreamEvent = Union[PartialEvent, ReviseEvent, FinalEvent, MetaEvent]

def default_config() -> dict[str, Any]: ...
class Priors(dict[str, Any]):
    def __init__(
        self,
        *,
        wpm: Optional[float] = None,
        carrier_hz: Optional[float] = None,
        alphabet: Optional[str] = None,
        packs: Optional[List[str]] = None,
        polarity: Optional[Literal["bright", "dark"]] = None,
        front_end: Optional[Literal["tone", "taps", "video"]] = None,
        weight: Optional[float] = None,
    ) -> None: ...

Snapshot = Union[str, bytes, dict[str, Any]]

def decode_pcm(samples: Samples, sr: int, priors: Optional[dict[str, Any]] = None, **config: Any) -> DecodeResult: ...
def priors_from_snapshot(snapshot: Snapshot, elapsed_s: Optional[float] = None, half_life_s: Optional[float] = None) -> dict[str, Any]: ...
def decode_file(path: Union[str, os.PathLike[str]], **config: Any) -> DecodeResult: ...

class StreamDecoder:
    sr: int
    def __init__(self, sr: int, priors: Optional[dict[str, Any]] = None, **config: Any) -> None: ...
    @classmethod
    def resume(cls, snapshot: Snapshot, sr: int, half_life_s: Optional[float] = None, **config: Any) -> "StreamDecoder": ...
    def snapshot(self, text_context: bool = True) -> dict[str, Any]: ...
    def push(self, samples: Samples) -> List[StreamEvent]: ...
    def flush(self) -> List[StreamEvent]: ...
    @property
    def text(self) -> str: ...
